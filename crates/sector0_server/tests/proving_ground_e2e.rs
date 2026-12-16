#![recursion_limit = "256"]

use std::f32::consts::FRAC_PI_2;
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
use mcrs_minecraft_engine_world::world::storage::column::{
    ColumnIndex, ColumnPos, ColumnSections, ColumnSlot,
};
use mcrs_minecraft_engine_world::world::storage::section::SectionIndex;
use mcrs_minecraft_engine_world::world::storage::section_stage::SectionStage;
use mcrs_minecraft_engine_world::world::sub_app::{
    DimDespawnQueue, DimSpawnQueue, DimSpawnRequest, DimensionLabel,
};
use mcrs_minecraft_engine_world::world_placement::WorldPlacement;
use mcrs_minecraft_game_mode::GameMode;
use mcrs_minecraft_heightmap::{
    MotionHeightmap, NoLeavesHeightmap, SolidHeightmap, SurfaceHeightmap,
};
use mcrs_minecraft_item::{ItemDefinitions, Items};
use mcrs_minecraft_network::event::Trigger;
use mcrs_minecraft_network::metrics::PacketDispatcher;
use mcrs_minecraft_network::{ConnectionState, Instant};
use mcrs_minecraft_protocol::packets::common;
use mcrs_minecraft_protocol::packets::table::row_of;
use mcrs_minecraft_protocol::uuid::Uuid;
use mcrs_minecraft_protocol::{Bounded, Decode, Encode, Packet, RawBytes, VarInt};
use mcrs_minecraft_protocol_game::player::PlayerAction;
use mcrs_minecraft_protocol_game::serverbound::{
    ServerboundChatCommand, ServerboundCommandSuggestion, ServerboundCustomPayload,
    ServerboundMovePlayerPos, ServerboundPlayerAction, ServerboundPlayerLoaded,
};
use mcrs_minecraft_protocol_game::table::game_clientbound;
use mcrs_minecraft_protocol_game::{Direction, MoveFlags};
use mcrs_minecraft_registries::{Declaration, Registries, Resolver};
use mcrs_minecraft_resource::{ResourceKeyBuf, ResourceLocation, rl};
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::{BlockPos, BlockStateId, LocalPos, SectionPos};

use sector0_protocol::limits::MAX_SERVERBOUND_FRAME;
use sector0_protocol::messages::{
    ClientMessage, FLAG_BLOWOUT_VENTING, FLAG_TURRET_DETACHED, ImpactKind, NpcPosture, OpticMode,
    SeatActionKind, SeatActionMsg, ServerMessage, VehicleInputMsg,
};
use sector0_protocol::{PROTOCOL_VERSION, decode_server, encode_client};
use sector0_server::Sector0ServerPlugin;
use sector0_server::ballistics_plugin::SpawnProjectileRequest;
use sector0_server::destruct_plugin::SectorRestoreJournalRes;
use sector0_server::npc_plugin::{
    PROVING_GROUND_NPC_SPAWNS, RagdollNpc, ZONE_BIT_HEAD, ZONE_BIT_LEFT_ARM, ZONE_BIT_LEFT_LEG,
    ZONE_BIT_RIGHT_ARM, ZONE_BIT_RIGHT_LEG, ZONE_BIT_STOMACH, ZONE_BIT_THORAX,
};
use sector0_server::proving_ground::{
    BRICK_WALL_X_RANGE, BRICK_WALL_Z, FENCE_X_RANGE, FENCE_Y, FENCE_Z, GROUND_SURFACE_Y,
    PLAYER_ABRAMS_SPAWN, ProvingGroundState, TARGET_ABRAMS_SPAWN,
};
use sector0_server::vehicle_plugin::{Vehicle, VehicleCatalog, VehicleOccupant};

const DRIVER_UUID: Uuid = Uuid::from_u128(0x101);
const GUNNER2_UUID: Uuid = Uuid::from_u128(0x202);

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
            uuid: DRIVER_UUID,
            name: "Driver".into(),
            level: 2,
            bypasses_player_limit: false,
        }]));
        app.insert_resource(DefaultOpLevel(PlayerOpLevel(0)));
        app.insert_resource(DefaultGameMode(GameMode::Survival));

        app.finish();
        app.world_mut()
            .resource_mut::<NextState<AppState>>()
            .set(AppState::Playing);
        app.update();

        // Advance host entity IDs before spawning the overworld dimension so host
        // DimensionLabel(dim) is guaranteed distinct from sub-app WorldDim.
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

        let (host_dim, sub_app_dim) = {
            let mut cells = app.world_mut().resource_mut::<DimCells>();
            let sub = cells
                .cell_sub_apps_mut(dim)
                .next()
                .expect("dim sub_app")
                .world_mut();
            let host_dim = sub.resource::<DimensionLabel>().0;
            let sub_app_dim = sub
                .query_filtered::<Entity, With<WorldDim>>()
                .single(sub)
                .expect("sub-app WorldDim exists");
            (host_dim, sub_app_dim)
        };
        assert_eq!(host_dim, dim);
        assert_ne!(host_dim, sub_app_dim);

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
        self.join_player_facing(uuid, name, pos, 0.0, 0.0)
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
        // Mark client loaded so movement packets process immediately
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

    fn send_sector0_raw(&mut self, session: PlayerSession, payload_bytes: &[u8]) {
        let channel: ResourceLocation<'_> = rl!("sector0:v1");
        let pkt = ServerboundCustomPayload(common::serverbound::Payload::Raw(
            common::serverbound::CustomPayload {
                channel,
                data: Bounded(RawBytes(payload_bytes)),
            },
        ));
        self.send_packet(session, &pkt);
    }

    fn send_sector0_unbounded_raw(&mut self, session: PlayerSession, payload_bytes: &[u8]) {
        let channel: ResourceLocation<'_> = rl!("sector0:v1");
        let mut data = Vec::with_capacity(16 + payload_bytes.len());
        channel.encode(&mut data).unwrap();
        data.extend_from_slice(payload_bytes);
        let id = row_of(
            mcrs_minecraft_protocol_game::table::game_serverbound::NAMES,
            "custom_payload",
        )
        .unwrap();
        let sent = self
            .app
            .world_mut()
            .resource_mut::<DimInputs>()
            .try_send_serverbound(
                self.dim,
                InboundPlayerPacket {
                    session,
                    id,
                    data: Bytes::from(data),
                    trigger: Some(Trigger::of::<ServerboundCustomPayload<'static>>()),
                    acknowledged_tick: 0,
                    arrival: Instant::now(),
                },
            );
        assert!(sent.is_ok());
    }

    fn send_sector0(&mut self, session: PlayerSession, msg: &ClientMessage) {
        let bytes = encode_client(msg).expect("client msg encodes");
        self.send_sector0_raw(session, &bytes);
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

    fn blocks_resource(&mut self) -> Blocks {
        self.dim_world().resource::<Blocks>().clone()
    }
}

fn decode_sector0_packets(packets: &[OutboundPlayerPacket]) -> Vec<ServerMessage> {
    let custom_payload_id = row_of(game_clientbound::NAMES, "custom_payload").unwrap();
    let mut out = Vec::new();
    for pkt in packets {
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

#[test]
fn payload_bridge_moves_abrams_clamps_seat_and_rejects_nan_inputs() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_anchor, driver) = server.join_player_facing(
        DRIVER_UUID,
        "Driver",
        DVec3::new(0.0, ground_y, 12.0),
        180.0,
        0.0,
    );

    let player_vid = {
        let world = server.dim_world();
        world
            .resource::<ProvingGroundState>()
            .player_vehicle_id
            .expect("proving ground spawned player Abrams")
    };

    // Enter driver_main seat
    server.send_sector0(
        driver,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: player_vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(1);

    // Try walking away via vanilla movement packet while seated -> must stay clamped to seat!
    server.send_packet(
        driver,
        &ServerboundMovePlayerPos {
            position: DVec3::new(100.0, ground_y, 100.0).into(),
            flags: MoveFlags::new().with_on_ground(true),
        },
    );
    server.ticks_all(1);
    let driver_entity = server.player_entity(driver);
    {
        let world = server.dim_world();
        let t = world.get::<Transform>(driver_entity).unwrap();
        assert!(
            t.translation.distance(DVec3::new(
                PLAYER_ABRAMS_SPAWN[0],
                PLAYER_ABRAMS_SPAWN[1],
                PLAYER_ABRAMS_SPAWN[2]
            )) < 5.0,
            "seated player must remain clamped inside Abrams instead of rubber-banding to (100, 100): {:?}",
            t.translation
        );
    }

    // Drive forward for 20 ticks (1.0 s) and assert broadcast packets fan out via
    // immediate `SinglePlayer` + `OwnEntityState` (never `AllInDim` / `Replication`).
    let mut emitted_states = Vec::new();
    let mut saw_single_player_own_state = false;
    let mut saw_track_rut = false;
    for seq in 1..=20 {
        server.send_sector0(
            driver,
            &ClientMessage::VehicleInput(VehicleInputMsg {
                vehicle_id: player_vid,
                seq,
                throttle: 1.0,
                steer: 0.0,
                brake: false,
                aim_world: [0.0, (ground_y + 1.0) as f32, -40.0],
                fire_primary: false,
                fire_secondary: false,
                selected_ammo_slot: 0,
                headlights_on: true,
                stabilizer_on: true,
                optic_mode: OpticMode::Normal,
                optic_zoom_index: 0,
                repair_requested: false,
                ess_on: false,
                ir_spotlight_on: false,
                hunter_killer_active: false,
                commander_slew_requested: false,
                commander_aim_world: [0.0; 3],
            }),
        );
        let pkts = server.ticks_all(1);
        for pkt in &pkts {
            if matches!(pkt.data, PacketPayload::Replication(_)) {
                let s0 = decode_sector0_packets(std::slice::from_ref(pkt));
                assert!(
                    s0.is_empty(),
                    "Sector-0 broadcasts must never route through deferred PacketPayload::Replication"
                );
            }
            if matches!(pkt.target, PacketTarget::SinglePlayer(s) if s == driver)
                && matches!(pkt.data, PacketPayload::OwnEntityState(_))
                && !decode_sector0_packets(std::slice::from_ref(pkt)).is_empty()
            {
                saw_single_player_own_state = true;
            }
        }
        for msg in decode_sector0_packets(&pkts) {
            match msg {
                ServerMessage::VehicleState(vs) if vs.vehicle_id == player_vid => {
                    emitted_states.push(vs);
                }
                ServerMessage::BlockDecalBatch(batch)
                    if batch
                        .decals
                        .iter()
                        .any(|d| d.kind == sector0_protocol::messages::DecalKind::TrackRut) =>
                {
                    saw_track_rut = true;
                }
                _ => {}
            }
        }
    }
    assert!(
        saw_single_player_own_state,
        "broadcast OutboundPlayerPackets must fan out via PacketTarget::SinglePlayer + OwnEntityState"
    );
    assert!(
        !saw_track_rut,
        "server must not emit block-snapped TrackRut decals while driving (client renders smooth ribbons)"
    );
    let last_state = emitted_states.last().expect("VehicleState emitted");
    assert!(
        last_state.pos[2] < PLAYER_ABRAMS_SPAWN[2] - 0.5,
        "Abrams must move forward (-Z) on valid throttle; got z={}",
        last_state.pos[2]
    );
    let pos_before_bad_input = last_state.pos;

    // Review Focus #5: inject NaN aim_world, NaN throttle, truncated frame, wrong PROTOCOL_VERSION, and oversized (> MAX_SERVERBOUND_FRAME) payload
    let build_raw_vehicle_input = |version: u16, throttle: f32, aim_x: f32| {
        let mut frame = Vec::new();
        frame.extend_from_slice(&version.to_be_bytes());
        frame.push(0x01); // VehicleInput
        frame.extend_from_slice(&player_vid.to_be_bytes());
        frame.extend_from_slice(&99_u32.to_be_bytes());
        frame.extend_from_slice(&throttle.to_be_bytes());
        frame.extend_from_slice(&0.0_f32.to_be_bytes());
        frame.push(0); // brake=false
        frame.extend_from_slice(&aim_x.to_be_bytes());
        frame.extend_from_slice(&((ground_y + 1.0) as f32).to_be_bytes());
        frame.extend_from_slice(&(-40.0_f32).to_be_bytes());
        frame.extend_from_slice(&[0, 0, 0, 0, 1, 0, 0]);
        frame
    };
    let nan_aim_frame = build_raw_vehicle_input(PROTOCOL_VERSION, 0.0, f32::NAN);
    let nan_throttle_frame = build_raw_vehicle_input(PROTOCOL_VERSION, f32::NAN, 0.0);
    let wrong_version_frame = build_raw_vehicle_input(PROTOCOL_VERSION.wrapping_add(1), 1.0, 0.0);
    let mut oversized_frame = vec![0xAA; MAX_SERVERBOUND_FRAME + 1];
    oversized_frame[..2].copy_from_slice(&PROTOCOL_VERSION.to_be_bytes());
    oversized_frame[2] = 0x01;

    server.send_sector0_raw(driver, &nan_aim_frame);
    server.send_sector0_raw(driver, &nan_throttle_frame);
    server.send_sector0_raw(driver, &wrong_version_frame);
    server.send_sector0_raw(driver, &[0x00, 0x01, 0x01, 0xFF]); // truncated
    server.send_sector0_unbounded_raw(driver, &oversized_frame);
    let pkts = server.ticks_all(2);

    let states_after: Vec<_> = decode_sector0_packets(&pkts)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::VehicleState(vs) if vs.vehicle_id == player_vid => Some(vs),
            _ => None,
        })
        .collect();
    let latest = states_after.last().expect("vehicle still ticking");
    assert!(latest.pos.iter().all(|v| v.is_finite()));
    assert!(latest.turret_yaw_rad.is_finite());
    assert!(latest.turret_pitch_rad.is_finite());
    assert!((latest.pos[2] - pos_before_bad_input[2]).abs() < 5.0);
}

#[test]
fn hybrid_crew_and_second_player_rcws_takeover() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_a1, driver) = server.join_player_facing(
        DRIVER_UUID,
        "Driver",
        DVec3::new(0.0, ground_y, 12.0),
        180.0,
        0.0,
    );
    let (_a2, p2) = server.join_player_facing(
        GUNNER2_UUID,
        "Gunner2",
        DVec3::new(2.0, ground_y, 12.0),
        145.0,
        0.0,
    );

    let player_vid = server
        .dim_world()
        .resource::<ProvingGroundState>()
        .player_vehicle_id
        .unwrap();

    server.send_sector0(
        driver,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: player_vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(1);

    // Solo driver presses secondary fire (Space) -> fires coax + unmanned RCWS and heats barrels
    let mut saw_secondary_spawn = false;
    let mut max_rcws_heat = 0.0_f32;
    for seq in 1..=6 {
        server.send_sector0(
            driver,
            &ClientMessage::VehicleInput(VehicleInputMsg {
                vehicle_id: player_vid,
                seq,
                throttle: 0.0,
                steer: 0.0,
                brake: true,
                aim_world: [0.0, (ground_y + 2.0) as f32, -30.0],
                fire_primary: false,
                fire_secondary: true,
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
                commander_aim_world: [0.0; 3],
            }),
        );
        for msg in decode_sector0_packets(&server.ticks_all(1)) {
            match msg {
                ServerMessage::ProjectileSpawn(p)
                    if p.owner_vehicle_id == player_vid
                        && (p.shell_id == "762x51_m80" || p.shell_id == "127x99_m33") =>
                {
                    saw_secondary_spawn = true;
                }
                ServerMessage::VehicleState(vs) if vs.vehicle_id == player_vid => {
                    if let Some(&h) = vs.barrel_heat.get(2) {
                        max_rcws_heat = max_rcws_heat.max(h);
                    }
                }
                _ => {}
            }
        }
    }
    assert!(
        saw_secondary_spawn,
        "solo secondary fire must fire coax/RCWS"
    );
    assert!(
        max_rcws_heat > 0.0,
        "solo secondary fire must increment unmanned RCWS barrel_heat"
    );

    // Player 2 enters rcws_mg and takes over RCWS aiming (+X right) while driver aims main turret (-Z straight)
    server.send_sector0(
        p2,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: player_vid,
            seat_id: "rcws_mg".into(),
        }),
    );
    server.ticks_all(1);

    let mut latest_state = None;
    for seq in 10..=25 {
        server.send_sector0(
            driver,
            &ClientMessage::VehicleInput(VehicleInputMsg {
                vehicle_id: player_vid,
                seq,
                throttle: 0.0,
                steer: 0.0,
                brake: true,
                aim_world: [0.0, (ground_y + 1.5) as f32, -50.0],
                fire_primary: false,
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
                commander_aim_world: [0.0; 3],
            }),
        );
        server.send_sector0(
            p2,
            &ClientMessage::VehicleInput(VehicleInputMsg {
                vehicle_id: player_vid,
                seq,
                throttle: 0.0,
                steer: 0.0,
                brake: true,
                aim_world: [40.0, (ground_y + 2.0) as f32, 8.0],
                fire_primary: true,
                fire_secondary: false,
                selected_ammo_slot: 0,
                headlights_on: false,
                stabilizer_on: true,
                optic_mode: OpticMode::Flir,
                optic_zoom_index: 1,
                repair_requested: false,
                ess_on: false,
                ir_spotlight_on: false,
                hunter_killer_active: false,
                commander_slew_requested: false,
                commander_aim_world: [0.0; 3],
            }),
        );
        for msg in decode_sector0_packets(&server.ticks_all(1)) {
            if let ServerMessage::VehicleState(vs) = msg
                && vs.vehicle_id == player_vid
            {
                latest_state = Some(vs);
            }
        }
    }
    let state = latest_state.expect("VehicleState received");
    assert!(
        state.turret_yaw_rad.abs() < 0.15,
        "driver must retain main turret straight forward (-Z): yaw={}",
        state.turret_yaw_rad
    );
    assert!(
        state.rcws_yaw_rad.abs() > 0.6,
        "Player 2 in rcws_mg must slew RCWS independently toward +X: rcws_yaw={}",
        state.rcws_yaw_rad
    );

    // Player 2 switches to gunner_override and slews main turret toward -X while driver keeps hull throttle
    server.send_sector0(
        p2,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::SwitchSeat,
            vehicle_id: player_vid,
            seat_id: "gunner_override".into(),
        }),
    );
    server.ticks_all(1);
    let mut override_state = None;
    for seq in 30..=45 {
        server.send_sector0(
            driver,
            &ClientMessage::VehicleInput(VehicleInputMsg {
                vehicle_id: player_vid,
                seq,
                throttle: 1.0,
                steer: 0.0,
                brake: false,
                aim_world: [0.0, (ground_y + 1.5) as f32, -50.0],
                fire_primary: false,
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
                commander_aim_world: [0.0; 3],
            }),
        );
        server.send_sector0(
            p2,
            &ClientMessage::VehicleInput(VehicleInputMsg {
                vehicle_id: player_vid,
                seq,
                throttle: 0.0,
                steer: 0.0,
                brake: true,
                aim_world: [-40.0, (ground_y + 1.5) as f32, 8.0],
                fire_primary: false,
                fire_secondary: false,
                selected_ammo_slot: 0,
                headlights_on: false,
                stabilizer_on: true,
                optic_mode: OpticMode::Flir,
                optic_zoom_index: 1,
                repair_requested: false,
                ess_on: false,
                ir_spotlight_on: false,
                hunter_killer_active: false,
                commander_slew_requested: false,
                commander_aim_world: [0.0; 3],
            }),
        );
        for msg in decode_sector0_packets(&server.ticks_all(1)) {
            if let ServerMessage::VehicleState(vs) = msg
                && vs.vehicle_id == player_vid
            {
                override_state = Some(vs);
            }
        }
    }
    let ov = override_state.expect("VehicleState received during gunner_override");
    assert!(
        ov.turret_yaw_rad.abs() > 0.35,
        "gunner_override must slew main turret independently: yaw={}",
        ov.turret_yaw_rad
    );
    assert!(
        ov.pos[2] < PLAYER_ABRAMS_SPAWN[2] - 0.5,
        "driver_main must keep driving hull while gunner_override aims turret: z={}",
        ov.pos[2]
    );
}

#[test]
fn combat_blowout_turret_toss_medical_crater_cap_and_reset() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_a1, driver) = server.join_player_facing(
        DRIVER_UUID,
        "Driver",
        DVec3::new(0.0, ground_y, 12.0),
        180.0,
        0.0,
    );
    let (_a2, crew_victim) = server.join_player_facing(
        GUNNER2_UUID,
        "TargetCrew",
        DVec3::new(4.0, ground_y, -40.0),
        90.0,
        0.0,
    );

    let (player_vid, target_vid) = {
        let world = server.dim_world();
        let pg = world.resource::<ProvingGroundState>();
        (pg.player_vehicle_id.unwrap(), pg.target_vehicle_id.unwrap())
    };

    // Seat victim inside target Abrams
    server.send_sector0(
        crew_victim,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: target_vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(1);

    let (m829a4, m908_he, target_pos) = {
        let world = server.dim_world();
        let cat = world.resource::<VehicleCatalog>().clone();
        let spec = cat.get("m1a2_sepv3_abrams").unwrap();
        let target_pos = world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == target_vid)
            .unwrap()
            .chassis
            .pos;
        (
            spec.find_shell("m829a4").unwrap().clone(),
            spec.find_shell("m908_he").unwrap().clone(),
            target_pos,
        )
    };

    // 1) Fire APFSDS into target bustle (target rotated yaw = +PI/2 so bustle is along +X/+Z depending on orientation;
    // fire from side along -Z/+Z into target's bustle world offset!)
    let bustle_world = {
        let world = server.dim_world();
        let cat = world.resource::<VehicleCatalog>().clone();
        let geo = cat.geo("m1a2_sepv3_abrams").unwrap();
        let spec = cat.get("m1a2_sepv3_abrams").unwrap();
        let v = world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == target_vid)
            .unwrap();
        let bones = sector0_ballistics::BoneWorldTransforms::from_vehicle_pose(
            geo,
            spec,
            v.chassis.pos,
            v.chassis.rotation(),
            v.turret.yaw_rad,
            v.turret.pitch_rad,
            v.turret.rcws_yaw_rad,
            v.turret.rcws_pitch_rad,
        );
        let bmat = bones.get("bustle").unwrap();
        let pt = bmat.transform_point3(glam::Vec3::new(0.0, 33.5, 29.0));
        glam::DVec3::new(f64::from(pt.x), f64::from(pt.y), f64::from(pt.z))
    };

    {
        let world = server.dim_world();
        world.write_message(SpawnProjectileRequest {
            owner_vehicle_id: player_vid,
            shooter_player: None,
            shell: m829a4.clone(),
            origin: bustle_world + glam::DVec3::new(0.0, 0.0, 6.0),
            dir: glam::DVec3::new(0.0, 0.0, -1.0),
            seed: 42,
        });
    }
    let pkts = server.ticks_all(3);
    let msgs = decode_sector0_packets(&pkts);
    assert!(
        msgs.iter().any(|m| matches!(
            m,
            ServerMessage::ProjectileImpact(i)
                if i.hit_vehicle_id == Some(target_vid) && i.kind == ImpactKind::Blowout
        )),
        "bustle shot must trigger Blowout: {msgs:?}"
    );
    assert!(
        !msgs
            .iter()
            .any(|m| matches!(m, ServerMessage::TurretDetach(td) if td.vehicle_id == target_vid)),
        "intact blast door blowout must NOT toss turret"
    );
    assert!(
        msgs.iter().any(|m| matches!(
            m,
            ServerMessage::VehicleState(vs)
                if vs.vehicle_id == target_vid
                    && (vs.flags & FLAG_BLOWOUT_VENTING) != 0
                    && vs.bustle_ammo_count == 0
        )),
        "VehicleState must reflect FLAG_BLOWOUT_VENTING and empty bustle ammo"
    );

    // 2) Fire APFSDS into target hull ammo -> TurretDetach + XRayHit + CorpseRagdoll + MedicalState
    let hull_ammo_world = {
        let world = server.dim_world();
        let cat = world.resource::<VehicleCatalog>().clone();
        let geo = cat.geo("m1a2_sepv3_abrams").unwrap();
        let spec = cat.get("m1a2_sepv3_abrams").unwrap();
        let v = world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == target_vid)
            .unwrap();
        let bones = sector0_ballistics::BoneWorldTransforms::from_vehicle_pose(
            geo,
            spec,
            v.chassis.pos,
            v.chassis.rotation(),
            v.turret.yaw_rad,
            v.turret.pitch_rad,
            v.turret.rcws_yaw_rad,
            v.turret.rcws_pitch_rad,
        );
        let hmat = bones.get("hull_body").unwrap();
        let pt = hmat.transform_point3(glam::Vec3::new(-10.0, 14.0, 12.0));
        glam::DVec3::new(f64::from(pt.x), f64::from(pt.y), f64::from(pt.z))
    };

    {
        let world = server.dim_world();
        world.write_message(SpawnProjectileRequest {
            owner_vehicle_id: player_vid,
            shooter_player: None,
            shell: m829a4,
            origin: hull_ammo_world + glam::DVec3::new(0.0, 0.0, 6.0),
            dir: glam::DVec3::new(0.0, 0.0, -1.0),
            seed: 7,
        });
    }
    let pkts = server.ticks_all(3);
    let msgs = decode_sector0_packets(&pkts);
    assert!(
        msgs.iter().any(|m| matches!(
            m,
            ServerMessage::TurretDetach(td) if td.vehicle_id == target_vid
        )),
        "hull ammo detonation must emit TurretDetach"
    );
    assert!(
        msgs.iter().any(|m| matches!(
            m,
            ServerMessage::XRayHit(x) if x.target_vehicle_id == target_vid && x.target_knocked_out
        )),
        "hull ammo detonation must emit XRayHit with knocked_out"
    );
    assert!(
        msgs.iter()
            .any(|m| matches!(m, ServerMessage::MedicalState(_))),
        "hull ammo detonation must emit MedicalState for seated occupant"
    );
    assert!(
        msgs.iter()
            .any(|m| matches!(m, ServerMessage::CorpseRagdoll(_))),
        "catastrophic detonation must emit CorpseRagdoll for occupant"
    );
    assert!(
        msgs.iter().any(|m| matches!(
            m,
            ServerMessage::VehicleState(vs)
                if vs.vehicle_id == target_vid
                    && (vs.flags & FLAG_TURRET_DETACHED) != 0
                    && vs.crew_alive_mask == 0
        )),
        "target VehicleState must set FLAG_TURRET_DETACHED and crew_alive_mask == 0"
    );

    // 3) Fire multiple HE shells into the proving ground brick wall -> capped crater + decals + /s0 reset restores
    let wall_x = (*BRICK_WALL_X_RANGE.start() + *BRICK_WALL_X_RANGE.end()) / 2;
    let wall_z = BRICK_WALL_Z;
    let bedrock_y = GROUND_SURFACE_Y - 4;
    let blocks_res = server.blocks_resource();
    let bricks_id = blocks_res.default_state("minecraft:bricks").unwrap();
    let bedrock_id = blocks_res.default_state("minecraft:bedrock").unwrap();
    assert_eq!(server.block_at(wall_x, GROUND_SURFACE_Y, wall_z), bricks_id);

    let mut saw_decals = false;
    for i in 0..4 {
        {
            let world = server.dim_world();
            world.write_message(SpawnProjectileRequest {
                owner_vehicle_id: player_vid,
                shooter_player: None,
                shell: m908_he.clone(),
                origin: glam::DVec3::new(
                    f64::from(wall_x) + 0.5,
                    f64::from(GROUND_SURFACE_Y + 1),
                    f64::from(wall_z) + 5.0,
                ),
                dir: glam::DVec3::new(0.0, -0.05, -1.0).normalize(),
                seed: 100 + i,
            });
        }
        let pkts = server.ticks_all(3);
        for m in decode_sector0_packets(&pkts) {
            if let ServerMessage::BlockDecalBatch(batch) = m
                && !batch.decals.is_empty()
            {
                saw_decals = true;
            }
        }
    }
    assert!(saw_decals, "HE blast must emit BlockDecalBatch");
    assert_eq!(
        server.block_at(wall_x, GROUND_SURFACE_Y, wall_z),
        BlockStateId::AIR,
        "HE blast must breach proving ground brick wall"
    );
    assert_eq!(
        server.block_at(wall_x, bedrock_y, wall_z),
        bedrock_id,
        "repeated HE blasts must never break below crater depth cap / bedrock"
    );
    assert!(
        server
            .dim_world()
            .resource::<SectorRestoreJournalRes>()
            .0
            .pending_restore_count()
            > 0
    );

    // Run `/s0 reset` command and verify blocks restore from SectorRestoreJournal
    server.send_command(driver, "s0 reset");
    server.ticks_all(3);
    assert_eq!(
        server.block_at(wall_x, GROUND_SURFACE_Y, wall_z),
        bricks_id,
        "/s0 reset must restore destroyed brick wall blocks"
    );
    assert_eq!(
        server
            .dim_world()
            .resource::<SectorRestoreJournalRes>()
            .0
            .pending_restore_count(),
        0
    );
    let _ = (TARGET_ABRAMS_SPAWN, target_pos, FRAC_PI_2);
}

#[test]
fn lrf_smoke_fpe_ramming_downed_crawl_and_s0_commands() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_a1, driver) = server.join_player_facing(
        DRIVER_UUID,
        "Driver",
        DVec3::new(0.0, ground_y, 12.0),
        180.0,
        0.0,
    );
    let (_a2, non_op) = server.join_player_facing(
        GUNNER2_UUID,
        "Gunner2",
        DVec3::new(3.0, ground_y, 12.0),
        180.0,
        0.0,
    );

    let player_vid = server
        .dim_world()
        .resource::<ProvingGroundState>()
        .player_vehicle_id
        .unwrap();

    // 1) Seat driver, test LrfPing, SmokeDeploy (including smoke LRF occlusion), /s0 ammo, /s0 hit engine, FPE, /s0 repair
    server.send_sector0(
        driver,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: player_vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(1);

    let lrf_target = [
        TARGET_ABRAMS_SPAWN[0] as f32,
        (TARGET_ABRAMS_SPAWN[1] + 1.5) as f32,
        TARGET_ABRAMS_SPAWN[2] as f32,
    ];
    server.send_sector0(
        driver,
        &ClientMessage::LrfPing(sector0_protocol::messages::LrfPingMsg {
            vehicle_id: player_vid,
            aim_world: lrf_target,
        }),
    );
    server.send_sector0(driver, &ClientMessage::SmokeDeploy);
    let pkts = server.ticks_all(1);
    let msgs = decode_sector0_packets(&pkts);
    assert!(
        msgs.iter()
            .any(|m| matches!(m, ServerMessage::SmokeCloud(c) if c.vehicle_id == player_vid)),
        "SmokeDeploy must broadcast SmokeCloud"
    );
    let lrf_state = msgs
        .iter()
        .find_map(|m| match m {
            ServerMessage::VehicleState(vs) if vs.vehicle_id == player_vid => Some(vs),
            _ => None,
        })
        .expect("VehicleState received");
    assert!(
        lrf_state
            .lrf_distance_m
            .is_some_and(|d| d > 35.0 && d < 60.0),
        "LRF must measure distance to target Abrams before smoke; got {:?}",
        lrf_state.lrf_distance_m
    );
    assert!(
        lrf_state.smoke_charges < 12,
        "SmokeDeploy must decrement smoke_charges"
    );

    // Ping LRF again through newly deployed smoke clouds -> distance must be occluded (< 25 m)
    server.send_sector0(
        driver,
        &ClientMessage::LrfPing(sector0_protocol::messages::LrfPingMsg {
            vehicle_id: player_vid,
            aim_world: lrf_target,
        }),
    );
    let smoke_lrf = decode_sector0_packets(&server.ticks_all(1))
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::VehicleState(vs) if vs.vehicle_id == player_vid => Some(vs),
            _ => None,
        })
        .next_back()
        .expect("VehicleState received after smoke LRF");
    assert!(
        smoke_lrf
            .lrf_distance_m
            .is_some_and(|d| d > 0.5 && d < 25.0),
        "smoke clouds must occlude LRF reading; got {:?}",
        smoke_lrf.lrf_distance_m
    );

    // /s0 ammo + /s0 hit + FireExtinguisher + /s0 repair
    server.send_command(driver, "s0 ammo m908_he");
    server.send_command(driver, "s0 hit engine 300");
    let pkts = server.ticks_all(2);
    let vs = decode_sector0_packets(&pkts)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::VehicleState(v) if v.vehicle_id == player_vid => Some(v),
            _ => None,
        })
        .next_back()
        .unwrap();
    assert_eq!(vs.selected_ammo_slot, 2);
    assert_ne!(
        vs.flags & sector0_protocol::messages::FLAG_ENGINE_DISABLED,
        0
    );

    // Activate fire manually and verify ClientMessage::FireExtinguisher extinguishes it
    {
        let world = server.dim_world();
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == player_vid {
                v.damage.fuel_fire_active = true;
            }
        }
    }
    server.send_sector0(driver, &ClientMessage::FireExtinguisher);
    let pkts = server.ticks_all(1);
    let vs = decode_sector0_packets(&pkts)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::VehicleState(v) if v.vehicle_id == player_vid => Some(v),
            _ => None,
        })
        .next_back()
        .unwrap();
    assert_eq!(vs.flags & sector0_protocol::messages::FLAG_FIRE_ACTIVE, 0);

    server.send_command(driver, "s0 repair");
    let pkts = server.ticks_all(2);
    let vs = decode_sector0_packets(&pkts)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::VehicleState(v) if v.vehicle_id == player_vid => Some(v),
            _ => None,
        })
        .next_back()
        .unwrap();
    assert_eq!(
        vs.flags & sector0_protocol::messages::FLAG_ENGINE_DISABLED,
        0
    );

    // 2) Ram through proving ground oak_fence on West lane and verify journal restore
    let fence_x = (*FENCE_X_RANGE.start() + *FENCE_X_RANGE.end()) / 2;
    let blocks_res = server.blocks_resource();
    let fence_id = blocks_res.default_state("minecraft:oak_fence").unwrap();
    assert_eq!(server.block_at(fence_x, FENCE_Y, FENCE_Z), fence_id);
    {
        let world = server.dim_world();
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == player_vid {
                v.chassis.pos = glam::DVec3::new(
                    f64::from(fence_x) + 0.5,
                    f64::from(FENCE_Y),
                    f64::from(FENCE_Z) + 4.5,
                );
                v.chassis.vel = glam::DVec3::new(0.0, 0.0, -10.0);
                v.chassis.yaw_rad = 0.0;
            }
        }
    }
    for seq in 30..=48 {
        server.send_sector0(
            driver,
            &ClientMessage::VehicleInput(VehicleInputMsg {
                vehicle_id: player_vid,
                seq,
                throttle: 1.0,
                steer: 0.0,
                brake: false,
                aim_world: [fence_x as f32, (GROUND_SURFACE_Y + 1) as f32, -30.0],
                fire_primary: false,
                fire_secondary: false,
                selected_ammo_slot: 2,
                headlights_on: false,
                stabilizer_on: true,
                optic_mode: OpticMode::Normal,
                optic_zoom_index: 0,
                repair_requested: false,
                ess_on: false,
                ir_spotlight_on: false,
                hunter_killer_active: false,
                commander_slew_requested: false,
                commander_aim_world: [0.0; 3],
            }),
        );
        server.ticks_all(1);
    }
    assert_eq!(
        server.block_at(fence_x, FENCE_Y, FENCE_Z),
        BlockStateId::AIR,
        "Abrams must smash through oak_fence line cleanly"
    );
    server.send_command(driver, "s0 reset");
    server.ticks_all(2);
    assert_eq!(server.block_at(fence_x, FENCE_Y, FENCE_Z), fence_id);

    // 3) Exit seat -> player must remain ~3 m outside hull across ticks; inflict Downed thorax damage via `/s0 hit thorax 85`, verify crawl clamp + Pose::Swimming + /s0 spawn, target & hit hull_ammo
    server.send_sector0(
        driver,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Exit,
            vehicle_id: player_vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(3);
    let pos_before_down = {
        let world = server.dim_world();
        let (e, occ) = world
            .query_filtered::<(Entity, Option<&VehicleOccupant>, &Owner), With<Player>>()
            .iter(world)
            .find(|(_, _, o)| o.0 == driver)
            .map(|(e, occ, _)| (e, occ.cloned()))
            .unwrap();
        assert!(occ.is_none(), "VehicleOccupant must be removed on Exit");
        let pos = world.get::<Transform>(e).unwrap().translation;
        let v_pos = world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == player_vid)
            .unwrap()
            .chassis
            .pos;
        let dist_xz = ((pos.x - v_pos.x).powi(2) + (pos.z - v_pos.z).powi(2)).sqrt();
        assert!(
            dist_xz > 2.2,
            "exited player must remain ~3 m outside hull across ticks (not clamped back in): dist_xz={dist_xz}, pos={pos:?}, v_pos={v_pos:?}"
        );
        pos
    };
    server.send_command(driver, "s0 hit thorax 85");
    let pkts = server.ticks_all(2);
    assert!(decode_sector0_packets(&pkts).iter().any(|m| matches!(
        m,
        ServerMessage::MedicalState(ms) if ms.life_state == sector0_protocol::messages::LifeStateKind::Downed
    )));

    server.send_packet(
        driver,
        &ServerboundMovePlayerPos {
            position: DVec3::new(
                pos_before_down.x + 3.0,
                pos_before_down.y,
                pos_before_down.z,
            )
            .into(),
            flags: MoveFlags::new().with_on_ground(true),
        },
    );
    server.ticks_all(1);
    {
        let world = server.dim_world();
        let e = world
            .query_filtered::<(Entity, &Owner), With<Player>>()
            .iter(world)
            .find(|(_, o)| o.0 == driver)
            .unwrap()
            .0;
        let tf = world.get::<Transform>(e).unwrap();
        let pose = world.get::<mcrs_minecraft_pose::Pose>(e).unwrap();
        assert_eq!(*pose, mcrs_minecraft_pose::Pose::Swimming);
        assert!(
            (tf.translation.x - pos_before_down.x).abs() < 0.25,
            "downed player must crawl slowly instead of running 3m/tick: {:?}",
            tf.translation
        );
    }

    server.send_command(driver, "s0 repair");
    server.send_command(non_op, "s0 spawn");
    let denied_pkts = server.ticks_all(2);
    assert!(
        !decode_sector0_packets(&denied_pkts)
            .iter()
            .any(|m| matches!(m, ServerMessage::VehicleSpawn(_))),
        "non-OP GUNNER2_UUID must be denied /s0 spawn"
    );
    server.send_command(driver, "s0 spawn");
    let spawn_pkts = server.ticks_all(2);
    let spawned_vid = decode_sector0_packets(&spawn_pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::VehicleSpawn(vs) => Some(vs.vehicle_id),
            _ => None,
        })
        .expect("/s0 spawn must emit VehicleSpawn");

    server.send_command(driver, "s0 target");
    let target_pkts = server.ticks_all(2);
    assert!(
        decode_sector0_packets(&target_pkts)
            .iter()
            .any(|m| matches!(m, ServerMessage::VehicleSpawn(_))),
        "/s0 target must emit VehicleSpawn"
    );

    // Seat alive driver into freshly spawned Abrams and trigger `/s0 hit hull_ammo 500`
    server.send_sector0(
        driver,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: spawned_vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(1);
    server.send_command(driver, "s0 hit hull_ammo 500");
    let pkts = server.ticks_all(2);
    let hit_msgs = decode_sector0_packets(&pkts);
    assert!(
        hit_msgs.iter().any(|m| matches!(
            m,
            ServerMessage::XRayHit(x)
                if x.target_vehicle_id == spawned_vid
                    && x.impact_kind == ImpactKind::TurretToss
                    && x.target_knocked_out
        )),
        "/s0 hit hull_ammo must emit catastrophic XRayHit"
    );
    assert!(
        hit_msgs.iter().any(|m| matches!(
            m,
            ServerMessage::TurretDetach(td) if td.vehicle_id == spawned_vid
        )),
        "/s0 hit hull_ammo must emit TurretDetach"
    );
    assert!(
        hit_msgs
            .iter()
            .any(|m| matches!(m, ServerMessage::MedicalState(_))),
        "/s0 hit hull_ammo must emit MedicalState for seated occupant"
    );
    assert!(
        hit_msgs
            .iter()
            .any(|m| matches!(m, ServerMessage::CorpseRagdoll(_))),
        "/s0 hit hull_ammo must emit CorpseRagdoll for killed occupant"
    );
    let driver_entity = server.player_entity(driver);
    let (wreck_pos, kia_pos) = {
        let world = server.dim_world();
        let v = world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == spawned_vid)
            .unwrap();
        assert!(
            v.seats.is_empty() && v.driver_control.is_none(),
            "killed occupant must be cleared from Vehicle::seats and driver_control immediately"
        );
        assert_eq!(
            v.damage.crew_alive_mask(),
            0,
            "/s0 hit hull_ammo turret toss must zero crew_alive_mask"
        );
        (
            v.chassis.pos,
            world.get::<Transform>(driver_entity).unwrap().translation,
        )
    };
    let kia_dist_xz =
        ((kia_pos.x - wreck_pos.x).powi(2) + (kia_pos.z - wreck_pos.z).powi(2)).sqrt();
    assert!(
        kia_dist_xz > 2.2,
        "KIA occupant ejected from turret-tossed tank must be placed clear outside hull: dist={kia_dist_xz}, kia_pos={kia_pos:?}, wreck={wreck_pos:?}"
    );
    // KIA player must not crawl forward and must be rejected from boarding an intact tank.
    server.send_packet(
        driver,
        &ServerboundMovePlayerPos {
            position: DVec3::new(kia_pos.x + 1.5, kia_pos.y, kia_pos.z).into(),
            flags: MoveFlags::new().with_on_ground(true),
        },
    );
    server.send_sector0(
        driver,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: player_vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(1);
    {
        let world = server.dim_world();
        let tf = world.get::<Transform>(driver_entity).unwrap();
        assert!(
            (tf.translation - kia_pos).length() < 1e-4,
            "KIA player must stay locked at death spot with zero crawl: before={kia_pos:?}, after={:?}",
            tf.translation
        );
        assert!(
            world.get::<VehicleOccupant>(driver_entity).is_none(),
            "KIA player must be rejected from entering vehicles"
        );
    }
}

#[test]
fn slow_abrams_stops_cleanly_against_three_block_iron_bunker_wall() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let bunker_x = (*BRICK_WALL_X_RANGE.start() + *BRICK_WALL_X_RANGE.end()) / 2;
    let bunker_z = BRICK_WALL_Z - 8;
    let (_anchor, driver) = server.join_player(
        DRIVER_UUID,
        "Driver",
        DVec3::new(
            f64::from(bunker_x) + 0.5,
            ground_y,
            f64::from(bunker_z) - 8.0,
        ),
    );

    let player_vid = server
        .dim_world()
        .resource::<ProvingGroundState>()
        .player_vehicle_id
        .unwrap();

    // Position Abrams 2.06 m north of the 3-block iron_block bunker wall facing +Z (`yaw = PI`).
    {
        let world = server.dim_world();
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == player_vid {
                v.chassis.pos = glam::DVec3::new(
                    f64::from(bunker_x) + 0.5,
                    ground_y,
                    f64::from(bunker_z) - 6.0,
                );
                v.chassis.vel = glam::DVec3::ZERO;
                v.chassis.yaw_rad = std::f32::consts::PI;
            }
        }
    }

    server.send_sector0(
        driver,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: player_vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(1);

    // Hold W (`throttle = 1.0`) directly into the 3-block iron_block wall for 45 ticks.
    for seq in 1..=45 {
        server.send_sector0(
            driver,
            &ClientMessage::VehicleInput(VehicleInputMsg {
                vehicle_id: player_vid,
                seq,
                throttle: 1.0,
                steer: 0.0,
                brake: false,
                aim_world: [bunker_x as f32 + 0.5, (ground_y + 1.5) as f32, 0.0],
                fire_primary: false,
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
                commander_aim_world: [0.0; 3],
            }),
        );
        server.ticks_all(1);
    }

    let blocks_res = server.blocks_resource();
    let iron_id = blocks_res.default_state("minecraft:iron_block").unwrap();
    for dy in 0..=2 {
        assert_eq!(
            server.block_at(bunker_x, GROUND_SURFACE_Y + dy, bunker_z),
            iron_id,
            "3-block iron_block bunker wall must remain intact at dy={dy}"
        );
    }

    let world = server.dim_world();
    let v = world
        .query::<&Vehicle>()
        .iter(world)
        .find(|v| v.id == player_vid)
        .unwrap();
    assert!(
        v.chassis.pos.z > f64::from(bunker_z) - 5.2,
        "Abrams should have driven forward up to the iron bunker wall: pos={:?}",
        v.chassis.pos
    );
    assert!(
        v.chassis.pos.z + 3.9375 <= f64::from(bunker_z) + 0.3,
        "Abrams must stop outside the 3-block iron wall without phasing through: pos={:?}",
        v.chassis.pos
    );
    assert!(
        (v.chassis.pos.y - ground_y).abs() < 0.35,
        "Abrams must not climb onto the 3-block iron wall: pos={:?}",
        v.chassis.pos
    );
}

#[test]
fn turret_and_rcws_aim_parallax_hit_target_abrams_at_40m_and_ricochet_he_skips_blast() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_a1, driver) = server.join_player_facing(
        DRIVER_UUID,
        "Driver",
        DVec3::new(0.0, ground_y, 12.0),
        180.0,
        0.0,
    );
    let (_a2, rcws_gunner) = server.join_player_facing(
        GUNNER2_UUID,
        "RcwsGunner",
        DVec3::new(2.0, ground_y, 12.0),
        145.0,
        0.0,
    );

    let (player_vid, target_vid) = {
        let world = server.dim_world();
        let pg = world.resource::<ProvingGroundState>();
        (pg.player_vehicle_id.unwrap(), pg.target_vehicle_id.unwrap())
    };

    server.send_sector0(
        driver,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: player_vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.send_sector0(
        rcws_gunner,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: player_vid,
            seat_id: "rcws_mg".into(),
        }),
    );
    server.ticks_all(1);

    // 1) Aim main cannon at target Abrams hull side (~42 m muzzle-to-target) and fire via `fire_primary = true`.
    //    With ground-level chassis_pos parallax this pitched upward and overshot above the entire tank.
    let hull_aim = [
        TARGET_ABRAMS_SPAWN[0] as f32,
        (TARGET_ABRAMS_SPAWN[1] + 0.95) as f32,
        TARGET_ABRAMS_SPAWN[2] as f32,
    ];
    let mut main_impacted = false;
    let mut main_xray = false;
    for seq in 1..=3 {
        server.send_sector0(
            driver,
            &ClientMessage::VehicleInput(VehicleInputMsg {
                vehicle_id: player_vid,
                seq,
                throttle: 0.0,
                steer: 0.0,
                brake: true,
                aim_world: hull_aim,
                fire_primary: seq == 3,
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
                commander_aim_world: [0.0; 3],
            }),
        );
        let msgs = decode_sector0_packets(&server.ticks_all(1));
        if msgs.iter().any(|m| {
            matches!(
                m,
                ServerMessage::ProjectileImpact(i) if i.hit_vehicle_id == Some(target_vid)
            )
        }) {
            main_impacted = true;
        }
        if msgs.iter().any(|m| {
            matches!(
                m,
                ServerMessage::XRayHit(x) if x.target_vehicle_id == target_vid
            )
        }) {
            main_xray = true;
        }
    }
    assert!(
        main_impacted,
        "main cannon aimed at target Abrams at ~40m must impact target rather than overshooting"
    );
    assert!(
        main_xray,
        "main cannon impact must emit XRayHit for target Abrams"
    );

    // 2) Aim RCWS gunner at target Abrams turret side (`y + 1.9 m`) and fire `fire_primary = true` after settling slew.
    let turret_aim = [
        TARGET_ABRAMS_SPAWN[0] as f32,
        (TARGET_ABRAMS_SPAWN[1] + 1.9) as f32,
        TARGET_ABRAMS_SPAWN[2] as f32,
    ];
    let mut rcws_hit_target = false;
    for seq in 10..=16 {
        server.send_sector0(
            rcws_gunner,
            &ClientMessage::VehicleInput(VehicleInputMsg {
                vehicle_id: player_vid,
                seq,
                throttle: 0.0,
                steer: 0.0,
                brake: true,
                aim_world: turret_aim,
                fire_primary: seq == 15,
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
                commander_aim_world: [0.0; 3],
            }),
        );
        let msgs = decode_sector0_packets(&server.ticks_all(1));
        if msgs.iter().any(|m| {
            matches!(
                m,
                ServerMessage::ProjectileImpact(i) if i.hit_vehicle_id == Some(target_vid)
            )
        }) {
            rcws_hit_target = true;
        }
    }
    assert!(
        rcws_hit_target,
        "RCWS aimed at target Abrams at ~40m must impact target rather than overshooting"
    );

    // 3) Glancing ricochet of HE shell on target Abrams must NOT queue ExplosionRequest / crater ground below.
    let (m908_he, target_pos, target_yaw) = {
        let world = server.dim_world();
        let cat = world.resource::<VehicleCatalog>().clone();
        let spec = cat.get("m1a2_sepv3_abrams").unwrap();
        let v = world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == target_vid)
            .unwrap();
        (
            spec.find_shell("m908_he").unwrap().clone(),
            v.chassis.pos,
            v.chassis.yaw_rad,
        )
    };
    // Target Abrams is rotated +PI/2 around Y; aim at bustle_side_left at ~87 deg incidence angled upward (+Y)
    // so the ricocheting HE shell deflects into open air without hitting terrain.
    let bustle_left_pt = {
        let world = server.dim_world();
        let cat = world.resource::<VehicleCatalog>().clone();
        let geo = cat.geo("m1a2_sepv3_abrams").unwrap();
        let spec = cat.get("m1a2_sepv3_abrams").unwrap();
        let v = world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == target_vid)
            .unwrap();
        let bones = sector0_ballistics::BoneWorldTransforms::from_vehicle_pose(
            geo,
            spec,
            v.chassis.pos,
            v.chassis.rotation(),
            v.turret.yaw_rad,
            v.turret.pitch_rad,
            v.turret.rcws_yaw_rad,
            v.turret.rcws_pitch_rad,
        );
        let mat = bones.get("bustle").unwrap();
        let pt = mat.transform_point3(glam::Vec3::new(23.8, 33.5, 29.0));
        glam::DVec3::new(f64::from(pt.x), f64::from(pt.y), f64::from(pt.z))
    };
    let rot = glam::Quat::from_rotation_y(target_yaw);
    let theta = 87.0_f64.to_radians();
    let local_dir = glam::Vec3::new(theta.cos() as f32, 0.02, theta.sin() as f32).normalize();
    let world_dir = (rot * local_dir).as_dvec3().normalize();
    {
        let world = server.dim_world();
        world.write_message(SpawnProjectileRequest {
            owner_vehicle_id: player_vid,
            shooter_player: None,
            shell: m908_he,
            origin: bustle_left_pt - world_dir * 0.8,
            dir: world_dir,
            seed: 55,
        });
    }
    let pkts = server.ticks_all(3);
    let msgs = decode_sector0_packets(&pkts);
    assert!(
        msgs.iter().any(|m| matches!(
            m,
            ServerMessage::ProjectileImpact(i)
                if i.hit_vehicle_id == Some(target_vid) && i.kind == ImpactKind::Ricochet
        )),
        "glancing M908 HE shot must ricochet: {msgs:?}"
    );
    let ricochet_spawns = msgs
        .iter()
        .filter(|m| matches!(m, ServerMessage::ProjectileSpawn(_)))
        .count();
    assert!(
        ricochet_spawns >= 2,
        "ricochet must emit a new ProjectileSpawn for the deflected tracer (got {ricochet_spawns})"
    );
    assert!(
        !msgs
            .iter()
            .any(|m| matches!(m, ServerMessage::BlockDecalBatch(_))),
        "ricocheting HE shell must NOT trigger an ExplosionRequest / crater decal batch"
    );
    let grass_id = server
        .blocks_resource()
        .default_state("minecraft:grass_block")
        .unwrap();
    assert_eq!(
        server.block_at(
            target_pos.x.floor() as i32,
            GROUND_SURFACE_Y - 1,
            target_pos.z.floor() as i32
        ),
        grass_id
    );
}

#[test]
fn broadcast_fanout_zero_when_empty_and_immediate_single_player_per_client_with_spawn_before_state()
{
    let mut server = TestServer::start();
    // With 0 spawned players, stepping vehicles must emit ZERO Sector-0 packets.
    let empty_pkts = server.ticks_all(3);
    assert!(
        decode_sector0_packets(&empty_pkts).is_empty(),
        "must not emit Sector-0 packets when 0 players are spawned"
    );

    let ground_y = f64::from(GROUND_SURFACE_Y);
    // Join player 1 and verify VehicleSpawn precedes VehicleState on the join tick.
    let session1 = server
        .app
        .world_mut()
        .resource_mut::<PlayerSessionCounter>()
        .next();
    let anchor1 = server
        .app
        .world_mut()
        .spawn((
            GameProfile {
                id: DRIVER_UUID,
                username: "Driver".into(),
                properties: Vec::new(),
            },
            SessionBundle::placed(
                session1,
                SessionPlacement::new(Place::Joining(server.dim), 0),
            ),
        ))
        .id();
    server.app.world_mut().spawn(HostAnchorRef(anchor1));
    let snapshot1 = PersistedSnapshot::joining_player(
        DRIVER_UUID,
        "Driver".into(),
        DVec3::new(0.0, ground_y, 12.0),
        Vec2::ZERO,
        None,
    );
    assert!(
        server
            .app
            .world_mut()
            .resource_mut::<DimInputs>()
            .send_control(
                server.dim,
                ToDim::Spawn(InboundPlayerSpawn {
                    session: session1,
                    snapshot: snapshot1,
                    dimensions: Vec::new().into(),
                }),
            )
    );
    let join_pkts = server.ticks_all(2);
    let join_msgs = decode_sector0_packets(&join_pkts);
    let first_spawn_idx = join_msgs
        .iter()
        .position(|m| matches!(m, ServerMessage::VehicleSpawn(_)))
        .expect("joined player must receive VehicleSpawn");
    let first_state_idx = join_msgs
        .iter()
        .position(|m| matches!(m, ServerMessage::VehicleState(_)))
        .expect("joined player must receive VehicleState");
    assert!(
        first_spawn_idx < first_state_idx,
        "VehicleSpawn ({first_spawn_idx}) must arrive BEFORE VehicleState ({first_state_idx})"
    );
    assert!(
        join_msgs
            .iter()
            .any(|m| matches!(m, ServerMessage::SeatOccupancy(_))),
        "joined player must receive initial SeatOccupancy snapshot"
    );

    // Join player 2 -> every subsequent tick must fan out SinglePlayer OwnEntityState to BOTH clients.
    let (_a2, session2) =
        server.join_player(GUNNER2_UUID, "Gunner2", DVec3::new(6.0, ground_y, 12.0));
    let tick_pkts = server.ticks_all(1);
    let mut p1_states = 0usize;
    let mut p2_states = 0usize;
    for pkt in &tick_pkts {
        let decoded = decode_sector0_packets(std::slice::from_ref(pkt));
        if decoded.is_empty() {
            continue;
        }
        assert!(
            matches!(pkt.data, PacketPayload::OwnEntityState(_)),
            "Sector-0 packets must use non-deferred OwnEntityState"
        );
        match &pkt.target {
            PacketTarget::SinglePlayer(s) if *s == session1 => p1_states += decoded.len(),
            PacketTarget::SinglePlayer(s) if *s == session2 => p2_states += decoded.len(),
            other => panic!("unexpected Sector-0 packet target: {other:?}"),
        }
    }
    assert!(
        p1_states >= 2 && p2_states >= 2,
        "both players must receive fanout: p1={p1_states}, p2={p2_states}"
    );
}

#[test]
fn los_boarding_rejects_far_away_or_behind_wall_and_safe_exit_avoids_stone_wall() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let player_vid = server
        .dim_world()
        .resource::<ProvingGroundState>()
        .player_vehicle_id
        .unwrap();

    // 1) Beyond 3.5 m OBB surface reach -> rejected.
    let (_a1, far_player) =
        server.join_player(DRIVER_UUID, "FarDriver", DVec3::new(0.0, ground_y, 18.0));
    server.send_sector0(
        far_player,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: player_vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(1);
    let far_entity = server.player_entity(far_player);
    assert!(
        server
            .dim_world()
            .get::<VehicleOccupant>(far_entity)
            .is_none(),
        "boarding beyond 3.5m OBB reach must be rejected"
    );

    // 2) Within 2.0 m OBB reach but behind a 3-block solid stone wall -> rejected!
    // Place stone wall at z = 13 (x in -3..=3, y in GROUND_SURFACE_Y..=+2), player at z = 14.5 facing -Z (yaw = 180).
    let stone_id = server
        .blocks_resource()
        .default_state("minecraft:stone")
        .unwrap();
    {
        let world = server.dim_world();
        let dim = world
            .query_filtered::<Entity, With<WorldDim>>()
            .single(world)
            .unwrap();
        for x in -3..=3 {
            for dy in 0..=2 {
                world.write_message(mcrs_minecraft_engine_world::block_update::BlockSetRequest {
                    dimension: dim,
                    pos: BlockPos::new(x, GROUND_SURFACE_Y + dy, 13),
                    new_state: stone_id,
                    flags: mcrs_minecraft_simulation::BlockUpdateFlags::CLIENTS,
                    recursion_left: 0,
                });
            }
        }
    }
    server.ticks_all(1);
    {
        let world = server.dim_world();
        let mut tf = world.get_mut::<Transform>(far_entity).unwrap();
        tf.translation = DVec3::new(0.0, ground_y, 14.5);
        tf.rotation = mcrs_minecraft_engine_world::entity::physics::Rotation::new(180.0, 0.0);
    }
    server.send_sector0(
        far_player,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: player_vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(1);
    assert!(
        server
            .dim_world()
            .get::<VehicleOccupant>(far_entity)
            .is_none(),
        "boarding through a solid stone wall must be rejected by LOS check"
    );

    // 3) Facing 180 deg away at 0.5 m from side skirt (x = 2.3 vs half_w = 1.8) -> REJECTED (no blind close-range bypass)!
    {
        let world = server.dim_world();
        let mut tf = world.get_mut::<Transform>(far_entity).unwrap();
        tf.translation = DVec3::new(2.3, ground_y, 8.0);
        // yaw = -90 deg faces +X (180 deg away from tank at x = 0)
        tf.rotation = mcrs_minecraft_engine_world::entity::physics::Rotation::new(-90.0, 0.0);
    }
    server.send_sector0(
        far_player,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: player_vid,
            seat_id: "rcws_mg".into(),
        }),
    );
    server.ticks_all(1);
    assert!(
        server
            .dim_world()
            .get::<VehicleOccupant>(far_entity)
            .is_none(),
        "boarding 0.5m from side skirt facing 180 deg away must be rejected"
    );

    // 3b) Facing away at 1.7 m from side skirt -> also rejected!
    {
        let world = server.dim_world();
        let mut tf = world.get_mut::<Transform>(far_entity).unwrap();
        tf.translation = DVec3::new(3.5, ground_y, 8.0);
        tf.rotation = mcrs_minecraft_engine_world::entity::physics::Rotation::new(-90.0, 0.0);
    }
    server.send_sector0(
        far_player,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: player_vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(1);
    assert!(
        server
            .dim_world()
            .get::<VehicleOccupant>(far_entity)
            .is_none(),
        "boarding while facing away must be rejected"
    );

    // 4) Turn to face the tank (+90 deg yaw faces -X toward x = 0) -> enters cleanly and broadcasts SeatOccupancy!
    {
        let world = server.dim_world();
        let mut tf = world.get_mut::<Transform>(far_entity).unwrap();
        tf.translation = DVec3::new(3.5, ground_y, 8.0);
        tf.rotation = mcrs_minecraft_engine_world::entity::physics::Rotation::new(90.0, 0.0);
    }
    server.send_sector0(
        far_player,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: player_vid,
            seat_id: "driver_main".into(),
        }),
    );
    let enter_pkts = server.ticks_all(1);
    assert!(
        server
            .dim_world()
            .get::<VehicleOccupant>(far_entity)
            .is_some(),
        "boarding within 3.5m facing hull with clear LOS must succeed"
    );
    assert!(
        decode_sector0_packets(&enter_pkts).iter().any(|m| matches!(
            m,
            ServerMessage::SeatOccupancy(so) if so.vehicle_id == player_vid && so.occupants.len() == 1
        )),
        "Enter must broadcast SeatOccupancy"
    );

    // 5) Block the right-side dismount zone (+X at x = 2..=3, z = 7..=9) with stone, then Exit -> must pick safe left side instead of trapping in stone!
    {
        let world = server.dim_world();
        let dim = world
            .query_filtered::<Entity, With<WorldDim>>()
            .single(world)
            .unwrap();
        for x in 2..=4 {
            for z in 6..=10 {
                for dy in 0..=2 {
                    world.write_message(
                        mcrs_minecraft_engine_world::block_update::BlockSetRequest {
                            dimension: dim,
                            pos: BlockPos::new(x, GROUND_SURFACE_Y + dy, z),
                            new_state: stone_id,
                            flags: mcrs_minecraft_simulation::BlockUpdateFlags::CLIENTS,
                            recursion_left: 0,
                        },
                    );
                }
            }
        }
    }
    server.ticks_all(1);
    server.send_sector0(
        far_player,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Exit,
            vehicle_id: player_vid,
            seat_id: "driver_main".into(),
        }),
    );
    let exit_pkts = server.ticks_all(1);
    assert!(
        decode_sector0_packets(&exit_pkts).iter().any(|m| matches!(
            m,
            ServerMessage::SeatOccupancy(so) if so.vehicle_id == player_vid && so.occupants.is_empty()
        )),
        "Exit must broadcast empty SeatOccupancy"
    );
    let exit_pos = server
        .dim_world()
        .get::<Transform>(far_entity)
        .unwrap()
        .translation;
    let bx = exit_pos.x.floor() as i32;
    let by = exit_pos.y.floor() as i32;
    let bz = exit_pos.z.floor() as i32;
    assert_eq!(
        server.block_at(bx, by, bz),
        BlockStateId::AIR,
        "safe exit must never place player inside solid stone wall: exit_pos={exit_pos:?}"
    );
    assert_eq!(
        server.block_at(bx, by + 1, bz),
        BlockStateId::AIR,
        "safe exit must provide 2-block headroom: exit_pos={exit_pos:?}"
    );
}

#[test]
fn seated_player_inbound_mining_packets_are_authoritatively_dropped() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_a1, driver) = server.join_player_facing(
        DRIVER_UUID,
        "Miner",
        DVec3::new(0.0, ground_y, 12.0),
        180.0,
        0.0,
    );
    let player_vid = server
        .dim_world()
        .resource::<ProvingGroundState>()
        .player_vehicle_id
        .unwrap();

    // Register a real observer on `Received<ServerboundPlayerAction>` in the dim sub-app so we
    // verify `filter_seated_player_inbound_packets` drops packets BEFORE `InboundDispatch`!
    let action_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let hits_clone = Arc::clone(&action_hits);
    server.dim_world().add_observer(
        move |_on: bevy_ecs::observer::On<
            mcrs_minecraft_network::event::Received<ServerboundPlayerAction>,
        >| {
            hits_clone.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        },
    );

    let target_block = BlockPos::new(0, GROUND_SURFACE_Y - 1, 8);
    // 1) While UNSEATED, ServerboundPlayerAction MUST pass through to observers.
    server.send_packet(
        driver,
        &ServerboundPlayerAction {
            action: PlayerAction::StartDestroyBlock,
            pos: target_block,
            direction: Direction::Up,
            sequence: VarInt(1),
        },
    );
    server.ticks_all(1);
    assert_eq!(
        action_hits.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "unseated player mining packet must reach InboundDispatch observers"
    );

    // 2) Seat player inside Abrams.
    server.send_sector0(
        driver,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: player_vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(1);
    let driver_entity = server.player_entity(driver);
    assert!(
        server
            .dim_world()
            .get::<VehicleOccupant>(driver_entity)
            .is_some()
    );

    // 3) Send ServerboundPlayerAction (StartDestroyBlock + StopDestroyBlock) while SEATED
    //    PLUS a valid Sector-0 VehicleInput on the same tick.
    server.send_packet(
        driver,
        &ServerboundPlayerAction {
            action: PlayerAction::StartDestroyBlock,
            pos: target_block,
            direction: Direction::Up,
            sequence: VarInt(2),
        },
    );
    server.send_packet(
        driver,
        &ServerboundPlayerAction {
            action: PlayerAction::StopDestroyBlock,
            pos: target_block,
            direction: Direction::Up,
            sequence: VarInt(3),
        },
    );
    server.send_sector0(
        driver,
        &ClientMessage::VehicleInput(VehicleInputMsg {
            vehicle_id: player_vid,
            seq: 1,
            throttle: 0.0,
            steer: 0.0,
            brake: true,
            aim_world: [0.0, (ground_y + 2.0) as f32, -20.0],
            fire_primary: false,
            fire_secondary: false,
            selected_ammo_slot: 0,
            headlights_on: true,
            stabilizer_on: true,
            optic_mode: OpticMode::Normal,
            optic_zoom_index: 0,
            repair_requested: false,
            ess_on: false,
            ir_spotlight_on: false,
            hunter_killer_active: false,
            commander_slew_requested: false,
            commander_aim_world: [0.0; 3],
        }),
    );
    let pkts = server.ticks_all(2);

    // Observer count must remain strictly 1 (both seated mining packets dropped before InboundDispatch!),
    // while custom_payload still processed!
    assert_eq!(
        action_hits.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "seated player mining packets must be dropped before InboundDispatch observers run"
    );
    assert!(
        decode_sector0_packets(&pkts).iter().any(|m| matches!(
            m,
            ServerMessage::VehicleState(vs)
                if vs.vehicle_id == player_vid
                    && (vs.flags & sector0_protocol::messages::FLAG_HEADLIGHTS) != 0
        )),
        "valid sector0:v1 input must still pass while vanilla mining packets are dropped"
    );
}

#[test]
fn tank_vs_tank_and_tank_vs_walking_player_obb_collisions_push_and_damage() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_a1, bystander) =
        server.join_player(DRIVER_UUID, "Bystander", DVec3::new(0.0, ground_y, 3.0));

    let (player_vid, target_vid) = {
        let world = server.dim_world();
        let pg = world.resource::<ProvingGroundState>();
        (pg.player_vehicle_id.unwrap(), pg.target_vehicle_id.unwrap())
    };

    // 1) Tank-vs-Tank OBB collision: place player Abrams moving toward target Abrams at z = -31.5.
    {
        let world = server.dim_world();
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == player_vid {
                v.chassis.pos = glam::DVec3::new(0.0, ground_y, -33.5);
                v.chassis.vel = glam::DVec3::new(0.0, 0.0, -8.0);
                v.chassis.yaw_rad = 0.0;
            }
        }
    }
    server.ticks_all(4);
    {
        let world = server.dim_world();
        let mut pa = glam::DVec3::ZERO;
        let mut pb = glam::DVec3::ZERO;
        let mut vb_z = 0.0;
        for v in world.query::<&Vehicle>().iter(world) {
            if v.id == player_vid {
                pa = v.chassis.pos;
            } else if v.id == target_vid {
                pb = v.chassis.pos;
                vb_z = v.chassis.vel.z;
            }
        }
        // Player Abrams (half_l=3.94) + Target Abrams rotated 90 deg (half_w=1.80) = 5.74m center distance.
        assert!(
            (pa.z - pb.z).abs() >= 5.2,
            "overlapping tanks must separate along OBB MTV: pa={pa:?}, pb={pb:?}"
        );
        assert!(
            vb_z < -0.5,
            "impacted target Abrams must receive momentum impulse (-Z): vb_z={vb_z}"
        );
    }

    // 2) Tank-vs-Walking-Player OBB collision: place moving tank right onto bystander -> pushed out + blunt damage!
    let bystander_entity = server.player_entity(bystander);
    {
        let world = server.dim_world();
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == player_vid {
                v.chassis.pos = glam::DVec3::new(0.0, ground_y, 6.2);
                v.chassis.vel = glam::DVec3::new(0.0, 0.0, -6.0);
                v.chassis.yaw_rad = 0.0;
            }
        }
    }
    let pkts = server.ticks_all(2);
    let bystander_pos = server
        .dim_world()
        .get::<Transform>(bystander_entity)
        .unwrap()
        .translation;
    assert!(
        bystander_pos.z < 2.2,
        "moving tank must push walking player out of hull OBB: bystander_pos={bystander_pos:?}"
    );
    assert!(
        decode_sector0_packets(&pkts)
            .iter()
            .any(|m| matches!(m, ServerMessage::MedicalState(_))),
        "high-speed tank impact (>= 2.5 m/s) must emit MedicalState blunt damage"
    );
}

#[test]
fn he_blast_splash_damages_and_knocks_back_unseated_infantry() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let wall_x = (*BRICK_WALL_X_RANGE.start() + *BRICK_WALL_X_RANGE.end()) / 2;
    let wall_z = BRICK_WALL_Z;

    // Place unseated infantry 1.5 m behind the proving ground brick wall (`wall_z - 1.5`).
    let (_a1, victim) = server.join_player(
        GUNNER2_UUID,
        "BlastVictim",
        DVec3::new(f64::from(wall_x) + 0.5, ground_y, f64::from(wall_z) - 1.5),
    );
    let victim_entity = server.player_entity(victim);
    let (player_vid, m908_he) = {
        let world = server.dim_world();
        let vid = world
            .resource::<ProvingGroundState>()
            .player_vehicle_id
            .unwrap();
        let spec = world
            .resource::<VehicleCatalog>()
            .get("m1a2_sepv3_abrams")
            .unwrap();
        (vid, spec.find_shell("m908_he").unwrap().clone())
    };

    // Fire 120mm M908 HE straight into the brick wall right in front of the unseated player.
    {
        let world = server.dim_world();
        world.write_message(SpawnProjectileRequest {
            owner_vehicle_id: player_vid,
            shooter_player: None,
            shell: m908_he,
            origin: glam::DVec3::new(
                f64::from(wall_x) + 0.5,
                ground_y + 1.0,
                f64::from(wall_z) + 5.0,
            ),
            dir: glam::DVec3::new(0.0, 0.0, -1.0),
            seed: 908,
        });
    }
    let pkts = server.ticks_all(3);
    let s0_msgs = decode_sector0_packets(&pkts);

    // 1) MedicalState + lethal / severe damage applied (wall shattered -> clear LOS at ~1.5-2.0m).
    assert!(
        s0_msgs
            .iter()
            .any(|m| matches!(m, ServerMessage::MedicalState(_))),
        "120mm M908 HE detonation at 1.5 m must emit MedicalState damage"
    );
    let med = server
        .dim_world()
        .get::<sector0_server::medical_plugin::PlayerMedical>(victim_entity)
        .unwrap()
        .0
        .clone();
    assert!(
        med.total_hp() < 260.0 || med.life_state != sector0_medical::LifeState::Alive,
        "unseated player 1.5 m from 120mm M908 HE must suffer severe/lethal damage: state={med:?}"
    );
    assert_eq!(
        med.life_state,
        sector0_medical::LifeState::Dead,
        "point-blank 120mm M908 HE at ~1.5m after shattering cover should kill infantry: state={med:?}"
    );
    assert!(
        s0_msgs
            .iter()
            .any(|m| matches!(m, ServerMessage::CorpseRagdoll(_))),
        "lethal HE blast must emit CorpseRagdoll"
    );

    // 2) ClientboundSetEntityMotion knockback packet emitted with clamped outward impulse (<= 12 m/s = 0.6 b/tick).
    let motion_id = row_of(game_clientbound::NAMES, "set_entity_motion").unwrap();
    let knockbacks: Vec<mcrs_minecraft_protocol_game::clientbound::ClientboundSetEntityMotion> =
        pkts.iter()
            .filter_map(|pkt| match &pkt.data {
                PacketPayload::OwnEntityState(bytes) => {
                    let mut slice = bytes.as_ref();
                    let id = VarInt::decode(&mut slice).ok()?;
                    (id.0 == motion_id)
                        .then(|| {
                            mcrs_minecraft_protocol_game::clientbound::ClientboundSetEntityMotion::decode(&mut slice).ok()
                        })
                        .flatten()
                }
                _ => None,
            })
            .collect();
    assert!(
        !knockbacks.is_empty(),
        "HE blast must send ClientboundSetEntityMotion knockback to unseated infantry"
    );
    let kb_vel = knockbacks[0].velocity.0;
    let kb_speed_mps = kb_vel.length() * 20.0;
    assert!(
        kb_speed_mps > 1.5 && kb_speed_mps <= 12.05,
        "blast knockback must be outward and clamped <= 12 m/s, got {kb_speed_mps:.2} m/s ({kb_vel:?})"
    );
    assert!(
        kb_vel.z < -0.05 && kb_vel.y > 0.02,
        "blast knockback must push away from blast (-Z) and slightly upward (+Y), got {kb_vel:?}"
    );
}

#[test]
fn moving_tank_deck_carries_standing_infantry_desant() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let player_vid = server
        .dim_world()
        .resource::<ProvingGroundState>()
        .player_vehicle_id
        .unwrap();

    // Stand unseated infantry on top of the Abrams rear engine deck (y = ground_y + 1.68, z = 10.2).
    let (_a1, rider) = server.join_player(
        GUNNER2_UUID,
        "TankDesant",
        DVec3::new(0.0, ground_y + 1.68, 10.2),
    );
    let rider_entity = server.player_entity(rider);

    // Give the Abrams steady forward velocity (-Z) for 10 ticks.
    for _ in 0..10 {
        {
            let world = server.dim_world();
            for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
                if v.id == player_vid {
                    v.chassis.vel = glam::DVec3::new(0.0, 0.0, -6.0);
                    v.chassis.yaw_rad = 0.0;
                }
            }
        }
        server.ticks_all(1);
    }

    let rider_pos = server
        .dim_world()
        .get::<Transform>(rider_entity)
        .unwrap()
        .translation;
    let tank_pos = server
        .dim_world()
        .query::<&Vehicle>()
        .iter(server.dim_world())
        .find(|v| v.id == player_vid)
        .unwrap()
        .chassis
        .pos;
    assert!(
        rider_pos.z < 8.5,
        "standing infantry on moving tank deck must be carried forward (-Z): rider={rider_pos:?}, tank={tank_pos:?}"
    );
    assert!(
        (rider_pos.z - (tank_pos.z + 2.2)).abs() < 1.2,
        "rider must stay on the moving tank deck instead of sliding off: rider={rider_pos:?}, tank={tank_pos:?}"
    );
}

#[test]
fn physical_shrapnel_fragments_stamp_decals_and_cap_active_count() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let wall_x = (*BRICK_WALL_X_RANGE.start() + *BRICK_WALL_X_RANGE.end()) / 2;
    let wall_z = BRICK_WALL_Z;

    // Unseated player observing near the brick wall so ServerMessages fan out.
    let (_a1, _obs) = server.join_player(
        DRIVER_UUID,
        "Observer",
        DVec3::new(f64::from(wall_x) + 6.0, ground_y, f64::from(wall_z) + 6.0),
    );
    let (player_vid, m829a4, m908_he) = {
        let world = server.dim_world();
        let vid = world
            .resource::<ProvingGroundState>()
            .player_vehicle_id
            .unwrap();
        let spec = world
            .resource::<VehicleCatalog>()
            .get("m1a2_sepv3_abrams")
            .unwrap();
        (
            vid,
            spec.find_shell("m829a4").unwrap().clone(),
            spec.find_shell("m908_he").unwrap().clone(),
        )
    };

    // Fire 3 kinetic APFSDS rounds into the brick wall (APFSDS triggers NO ExplosionRequest,
    // so any ShrapnelChips BlockDecalBatch comes strictly from physical shrapnel fragments!).
    for i in 0..3 {
        let world = server.dim_world();
        world.write_message(SpawnProjectileRequest {
            owner_vehicle_id: player_vid,
            shooter_player: None,
            shell: m829a4.clone(),
            origin: glam::DVec3::new(
                f64::from(wall_x) + 0.5,
                ground_y + 1.1,
                f64::from(wall_z) + 4.0,
            ),
            dir: glam::DVec3::new(0.0, -0.05, -1.0).normalize(),
            seed: 500 + i,
        });
    }
    let pkts = server.ticks_all(8);
    let msgs = decode_sector0_packets(&pkts);
    let spawn_count = msgs
        .iter()
        .filter(|m| matches!(m, ServerMessage::ProjectileSpawn(_)))
        .count();
    assert_eq!(
        spawn_count, 3,
        "shrapnel fragments must NOT spam ProjectileSpawn packets (expected only 3 shells, got {spawn_count})"
    );
    let saw_shrapnel_decal = msgs.iter().any(|m| {
        matches!(
            m,
            ServerMessage::BlockDecalBatch(b)
                if b.decals
                    .iter()
                    .any(|d| d.kind == sector0_protocol::messages::DecalKind::ShrapnelChips)
        )
    });
    assert!(
        saw_shrapnel_decal,
        "physical APFSDS impact shrapnel fragments must stamp ShrapnelChips decals on hit voxels"
    );

    // Rapid-fire 10 HE impacts to verify active fragments stay capped <= MAX_ACTIVE_FRAGMENTS (384).
    for i in 0..10 {
        let world = server.dim_world();
        world.write_message(SpawnProjectileRequest {
            owner_vehicle_id: player_vid,
            shooter_player: None,
            shell: m908_he.clone(),
            origin: glam::DVec3::new(
                f64::from(wall_x) + 0.5,
                ground_y + 2.0,
                f64::from(wall_z) + 3.0,
            ),
            dir: glam::DVec3::new(0.0, -0.4, -1.0).normalize(),
            seed: 900 + i,
        });
    }
    server.ticks_all(2);
    let frag_count = server
        .dim_world()
        .resource::<sector0_server::ballistics_plugin::ActiveProjectiles>()
        .0
        .iter()
        .filter(|p| p.is_fragment)
        .count();
    assert!(
        frag_count <= sector0_server::ballistics_plugin::MAX_ACTIVE_FRAGMENTS,
        "active shrapnel fragments must respect MAX_ACTIVE_FRAGMENTS = {}, got {frag_count}",
        sector0_server::ballistics_plugin::MAX_ACTIVE_FRAGMENTS
    );
}

#[test]
fn walking_player_pushing_turret_side_from_hull_deck_gets_strictly_horizontal_pushout() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);

    // Place unseated walking player on the Abrams mid-hull deck (`y = ground_y + 1.45`)
    // slightly intersecting the right turret side (`x = 1.40, z = 8.0`; tank center at `(0, -60, 8)`).
    let (_a1, walker) = server.join_player(
        GUNNER2_UUID,
        "DeckWalker",
        DVec3::new(1.40, ground_y + 1.45, 8.0),
    );
    let walker_entity = server.player_entity(walker);
    server.ticks_all(2);

    let pos = server
        .dim_world()
        .get::<Transform>(walker_entity)
        .unwrap()
        .translation;
    assert!(
        pos.x > 1.70,
        "walking player pushing into turret side from hull deck must be pushed horizontally outward: pos={pos:?}"
    );
    assert!(
        (pos.y - (ground_y + 1.45)).abs() < 0.08,
        "turret side collision must NEVER push walking player vertically upward onto turret roof: pos={pos:?}"
    );
}

#[test]
fn ragdoll_npc_direct_120mm_blowout_mg_headshot_and_commands() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);

    // Newly joined player receives initial RagdollNpcBatch with all 4 proving ground test NPCs.
    let (_a1, op_player) = server.join_player_facing(
        DRIVER_UUID,
        "NpcTester",
        DVec3::new(12.0, ground_y, 12.0),
        180.0,
        0.0,
    );
    let init_pkts = server.ticks_all(20);
    let init_msgs = decode_sector0_packets(&init_pkts);
    let initial_batch = init_msgs
        .iter()
        .find_map(|m| match m {
            ServerMessage::RagdollNpcBatch(b) => Some(b),
            _ => None,
        })
        .expect("joined player must receive initial RagdollNpcBatch");
    assert_eq!(
        initial_batch.npcs.len(),
        PROVING_GROUND_NPC_SPAWNS.len(),
        "proving ground must auto-spawn 4 test NPCs"
    );
    for ((expected_pos, _), entry) in PROVING_GROUND_NPC_SPAWNS
        .iter()
        .zip(initial_batch.npcs.iter())
    {
        assert_eq!(entry.posture, NpcPosture::Standing);
        assert!(
            (entry.pos[0] - expected_pos[0]).abs() < 0.05
                && (entry.pos[1] - expected_pos[1]).abs() < 0.05
                && (entry.pos[2] - expected_pos[2]).abs() < 0.05,
            "unexpected initial NPC spawn pos: got {:?}, expected {:?}",
            entry.pos,
            expected_pos
        );
    }

    let (player_vid, m829a4, m908_he, bmg_50) = {
        let world = server.dim_world();
        let vid = world
            .resource::<ProvingGroundState>()
            .player_vehicle_id
            .unwrap();
        let spec = world
            .resource::<VehicleCatalog>()
            .get("m1a2_sepv3_abrams")
            .unwrap();
        (
            vid,
            spec.find_shell("m829a4").unwrap().clone(),
            spec.find_shell("m908_he").unwrap().clone(),
            spec.find_shell("127x99_m33").unwrap().clone(),
        )
    };

    // Scenario A1: Direct 120mm APFSDS shot into NPC #3 torso at (-5.5, -60, -22) -> DeadTornOpen + Thorax|Stomach hole!
    let npc3_pos = PROVING_GROUND_NPC_SPAWNS[2].0;
    {
        let world = server.dim_world();
        world.write_message(SpawnProjectileRequest {
            owner_vehicle_id: player_vid,
            shooter_player: None,
            shell: m829a4,
            origin: glam::DVec3::new(npc3_pos[0], ground_y + 1.10, npc3_pos[2] + 6.0),
            dir: glam::DVec3::new(0.0, 0.0, -1.0),
            seed: 1201,
        });
    }
    let apfsds_pkts = server.ticks_all(2);
    let apfsds_msgs = decode_sector0_packets(&apfsds_pkts);
    let npc3 = server
        .dim_world()
        .query::<&RagdollNpc>()
        .iter(server.dim_world())
        .find(|n| (n.pos.x - npc3_pos[0]).abs() < 1.5 && (n.pos.z - npc3_pos[2]).abs() < 3.0)
        .expect("NPC #3 exists")
        .clone();
    assert_eq!(
        npc3.posture,
        NpcPosture::DeadTornOpen,
        "120mm APFSDS direct torso hit must kill NPC into DeadTornOpen"
    );
    assert_eq!(
        npc3.destroyed_zones_mask & (ZONE_BIT_THORAX | ZONE_BIT_STOMACH),
        ZONE_BIT_THORAX | ZONE_BIT_STOMACH,
        "120mm torso blowout must set Thorax | Stomach hole bits: mask={:#04x}",
        npc3.destroyed_zones_mask
    );
    assert!(
        npc3.impulse.is_finite()
            && npc3.pos.is_finite()
            && npc3.vel.is_finite()
            && npc3.impulse.x.hypot(npc3.impulse.z) <= 11.05
            && (1.5..=4.0).contains(&npc3.impulse.y)
            && npc3.impulse.length() <= 12.0,
        "120mm impulse must be finite and strictly clamped (<=11m/s horiz, 1.5..4m/s vert): {:?}",
        npc3.impulse
    );
    assert!(
        apfsds_msgs.iter().any(|m| matches!(
            m,
            ServerMessage::RagdollNpcBatch(b)
                if b.npcs.iter().any(|e| e.npc_id == npc3.npc_id
                    && e.posture == NpcPosture::DeadTornOpen
                    && e.event_seq > 0)
        )),
        "wire RagdollNpcBatch must broadcast DeadTornOpen update"
    );

    // Scenario A2: Direct 120mm M908 HE hit into NPC #4 chest at (6.0, -60, -24) -> DeadTornOpen + cavity + adjacent limb!
    let npc4_pos = PROVING_GROUND_NPC_SPAWNS[3].0;
    {
        let world = server.dim_world();
        world.write_message(SpawnProjectileRequest {
            owner_vehicle_id: player_vid,
            shooter_player: None,
            shell: m908_he,
            origin: glam::DVec3::new(npc4_pos[0], ground_y + 1.05, npc4_pos[2] + 6.0),
            dir: glam::DVec3::new(0.0, 0.0, -1.0),
            seed: 1202,
        });
    }
    server.ticks_all(2);
    let npc4 = server
        .dim_world()
        .query::<&RagdollNpc>()
        .iter(server.dim_world())
        .find(|n| (n.pos.x - npc4_pos[0]).abs() < 2.0 && (n.pos.z - npc4_pos[2]).abs() < 3.5)
        .expect("NPC #4 exists")
        .clone();
    assert_eq!(npc4.posture, NpcPosture::DeadTornOpen);
    assert_eq!(
        npc4.destroyed_zones_mask & (ZONE_BIT_THORAX | ZONE_BIT_STOMACH),
        ZONE_BIT_THORAX | ZONE_BIT_STOMACH
    );
    assert_ne!(
        npc4.destroyed_zones_mask & (ZONE_BIT_LEFT_ARM | ZONE_BIT_RIGHT_ARM | ZONE_BIT_HEAD),
        0,
        "120mm HE direct hit must also sever at least one adjacent limb: mask={:#04x}",
        npc4.destroyed_zones_mask
    );
    assert!(npc4.impulse.is_finite() && npc4.impulse.length() <= 12.0);

    // `/s0 npc` spawns a fresh 5th standing NPC 5 m ahead of caller on the ground, then 12.7mm headshot pops its head!
    server.send_command(op_player, "s0 npc");
    server.ticks_all(2);
    let spawned_npc = server
        .dim_world()
        .query::<&RagdollNpc>()
        .iter(server.dim_world())
        .max_by_key(|n| n.npc_id)
        .expect("newly spawned NPC exists")
        .clone();
    assert_eq!(spawned_npc.posture, NpcPosture::Standing);
    assert!(
        (spawned_npc.pos.x - 12.0).abs() < 0.5
            && (spawned_npc.pos.y - ground_y).abs() < 0.05
            && (spawned_npc.pos.z - 7.0).abs() < 0.5,
        "/s0 npc must spawn 5m ahead of player (yaw=180 => -Z) on the ground: pos={:?}",
        spawned_npc.pos
    );
    {
        let world = server.dim_world();
        world.write_message(SpawnProjectileRequest {
            owner_vehicle_id: player_vid,
            shooter_player: None,
            shell: bmg_50,
            origin: glam::DVec3::new(spawned_npc.pos.x, ground_y + 1.62, spawned_npc.pos.z + 4.0),
            dir: glam::DVec3::new(0.0, 0.0, -1.0),
            seed: 5050,
        });
    }
    server.ticks_all(2);
    let popped = server
        .dim_world()
        .query::<&RagdollNpc>()
        .iter(server.dim_world())
        .find(|n| n.npc_id == spawned_npc.npc_id)
        .expect("spawned NPC exists after headshot")
        .clone();
    assert_eq!(
        popped.posture,
        NpcPosture::DeadIntact,
        "12.7mm headshot must yield DeadIntact under unified strict dismemberment threshold"
    );
    assert_eq!(
        popped.destroyed_zones_mask, 0,
        "12.7mm headshot must not sever head under unified strict dismemberment threshold"
    );

    // `/s0 reset` despawns old NPCs via RagdollNpcDespawn and respawns 4 clean Standing test NPCs.
    let old_count = server
        .dim_world()
        .query::<&RagdollNpc>()
        .iter(server.dim_world())
        .count();
    assert_eq!(old_count, 5);
    server.send_command(op_player, "s0 reset");
    let reset_pkts = server.ticks_all(2);
    let reset_msgs = decode_sector0_packets(&reset_pkts);
    let despawn_count = reset_msgs
        .iter()
        .filter(|m| matches!(m, ServerMessage::RagdollNpcDespawn(_)))
        .count();
    assert_eq!(
        despawn_count, 5,
        "/s0 reset must emit RagdollNpcDespawn for every old NPC"
    );
    let fresh_npcs: Vec<RagdollNpc> = server
        .dim_world()
        .query::<&RagdollNpc>()
        .iter(server.dim_world())
        .cloned()
        .collect();
    assert_eq!(fresh_npcs.len(), 4);
    assert!(
        fresh_npcs
            .iter()
            .all(|n| n.posture == NpcPosture::Standing && n.destroyed_zones_mask == 0),
        "/s0 reset must respawn 4 clean Standing NPCs"
    );
}

#[test]
fn ragdoll_npc_slow_push_lean_knockdown_and_4s_get_up_zero_tank_hop() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_a1, _obs) = server.join_player_facing(
        DRIVER_UUID,
        "PushTester",
        DVec3::new(6.0, ground_y, 0.0),
        90.0,
        0.0,
    );

    let player_vid = server
        .dim_world()
        .resource::<ProvingGroundState>()
        .player_vehicle_id
        .unwrap();
    let npc1_id = server
        .dim_world()
        .query::<&RagdollNpc>()
        .iter(server.dim_world())
        .find(|n| (n.pos.x - 0.0).abs() < 0.5 && (n.pos.z - (-5.0)).abs() < 0.5)
        .expect("NPC #1 at (0, -60, -5) exists")
        .npc_id;

    // Position Abrams front bumper (`z - 3.94`) right in front of NPC #1 at `z = -5.0` and push gently at 2.0 m/s.
    {
        let world = server.dim_world();
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == player_vid {
                v.chassis.pos = glam::DVec3::new(0.0, ground_y, -0.65);
                v.chassis.vel = glam::DVec3::new(0.0, 0.0, -2.0);
                v.chassis.yaw_rad = 0.0;
            }
        }
    }

    let mut saw_leaning = false;
    let mut saw_knocked_down = false;
    let mut max_tank_abs_vy = 0.0_f64;

    for _ in 0..35 {
        {
            let world = server.dim_world();
            for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
                if v.id == player_vid {
                    v.chassis.vel.z = -2.0;
                    v.chassis.yaw_rad = 0.0;
                }
            }
        }
        server.ticks_all(1);
        let tank_vy = server
            .dim_world()
            .query::<&Vehicle>()
            .iter(server.dim_world())
            .find(|v| v.id == player_vid)
            .unwrap()
            .chassis
            .vel
            .y
            .abs();
        max_tank_abs_vy = max_tank_abs_vy.max(tank_vy);

        let npc = server
            .dim_world()
            .query::<&RagdollNpc>()
            .iter(server.dim_world())
            .find(|n| n.npc_id == npc1_id)
            .unwrap()
            .clone();
        if npc.posture == NpcPosture::Leaning && npc.anim_progress > 0.0 && npc.anim_progress < 1.0
        {
            saw_leaning = true;
        }
        if npc.posture == NpcPosture::KnockedDown {
            saw_knocked_down = true;
            break;
        }
    }

    assert!(
        saw_leaning,
        "gentle push (~2 m/s) must visibly ramp Leaning with 0 < anim_progress < 1 before knockdown"
    );
    assert!(
        saw_knocked_down,
        "sustained gentle push must transition Leaning -> KnockedDown"
    );
    assert!(
        max_tank_abs_vy < 0.15,
        "tank must NEVER hop/fly when pushing NPC (strict one-way coupling): max |vy|={max_tank_abs_vy:.4}"
    );

    // Back tank cleanly away from the knocked-down NPC and wait for 4.0s recovery -> GettingUp -> Standing.
    {
        let world = server.dim_world();
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == player_vid {
                v.chassis.pos = glam::DVec3::new(0.0, ground_y, 8.0);
                v.chassis.vel = glam::DVec3::ZERO;
            }
        }
    }

    // After 3.0s (60 ticks), NPC must still be KnockedDown (not yet past 4.0s timer).
    server.ticks_all(60);
    let mid_npc = server
        .dim_world()
        .query::<&RagdollNpc>()
        .iter(server.dim_world())
        .find(|n| n.npc_id == npc1_id)
        .unwrap()
        .clone();
    assert_eq!(
        mid_npc.posture,
        NpcPosture::KnockedDown,
        "NPC must stay KnockedDown until 4.0s timer elapses"
    );

    // Advance across the 4.0s threshold + 1.1s GettingUp duration and verify smooth GettingUp -> Standing!
    let mut saw_getting_up = false;
    let mut returned_standing = false;
    for _ in 0..60 {
        server.ticks_all(1);
        let npc = server
            .dim_world()
            .query::<&RagdollNpc>()
            .iter(server.dim_world())
            .find(|n| n.npc_id == npc1_id)
            .unwrap()
            .clone();
        if npc.posture == NpcPosture::GettingUp {
            saw_getting_up = true;
        }
        if saw_getting_up && npc.posture == NpcPosture::Standing {
            returned_standing = true;
            assert!(
                (npc.pos.y - ground_y).abs() < 0.05 && npc.anim_progress == 0.0,
                "recovered NPC must stand cleanly on ground: {npc:?}"
            );
            break;
        }
    }
    assert!(
        saw_getting_up,
        "NPC must transition through GettingUp after 4.0s knockdown timer"
    );
    assert!(
        returned_standing,
        "NPC must finish GettingUp and return cleanly to Standing"
    );
}

#[test]
fn ragdoll_npc_track_runover_crushes_and_pops_head_with_zero_tank_impulse() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_a1, _obs) = server.join_player_facing(
        DRIVER_UUID,
        "CrushTester",
        DVec3::new(8.0, ground_y, -5.0),
        90.0,
        0.0,
    );

    let player_vid = server
        .dim_world()
        .resource::<ProvingGroundState>()
        .player_vehicle_id
        .unwrap();

    // Place NPC #1 knocked down directly in the path of the Abrams' right track (x = +1.37),
    // and NPC #2 knocked down strictly under the center belly gap (x = 0.0) further ahead.
    let (track_npc_id, belly_npc_id) = {
        let world = server.dim_world();
        let mut all_npcs: Vec<(Entity, u32)> = world
            .query::<(Entity, &RagdollNpc)>()
            .iter(world)
            .map(|(e, n)| (e, n.npc_id))
            .collect();
        all_npcs.sort_by_key(|&(_, id)| id);
        let (e1, id1) = all_npcs[0];
        let (e2, id2) = all_npcs[1];
        if let Some(mut n1) = world.get_mut::<RagdollNpc>(e1) {
            n1.pos = glam::DVec3::new(1.37, ground_y, -5.0);
            n1.vel = glam::Vec3::ZERO;
            n1.posture = NpcPosture::KnockedDown;
            n1.lean_dir_rad = std::f32::consts::PI; // head along -Z at z = -5.72
            n1.get_up_timer_s = 4.0;
        }
        if let Some(mut n2) = world.get_mut::<RagdollNpc>(e2) {
            n2.pos = glam::DVec3::new(0.0, ground_y, -11.5);
            n2.vel = glam::Vec3::ZERO;
            n2.posture = NpcPosture::KnockedDown;
            n2.lean_dir_rad = std::f32::consts::PI;
            n2.get_up_timer_s = 4.0;
        }
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == player_vid {
                v.chassis.pos = glam::DVec3::new(0.0, ground_y, -0.5);
                v.chassis.vel = glam::DVec3::new(0.0, 0.0, -3.5);
                v.chassis.yaw_rad = 0.0;
            }
        }
        (id1, id2)
    };

    // Drive straight over the right-track knocked-down NPC and monitor tank vertical stability.
    let mut max_tank_abs_vy = 0.0_f64;
    let mut max_tank_y_dev = 0.0_f64;
    for _ in 0..30 {
        {
            let world = server.dim_world();
            for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
                if v.id == player_vid {
                    v.chassis.vel.z = -3.5;
                    v.chassis.yaw_rad = 0.0;
                }
            }
        }
        server.ticks_all(1);
        let chassis = server
            .dim_world()
            .query::<&Vehicle>()
            .iter(server.dim_world())
            .find(|v| v.id == player_vid)
            .unwrap()
            .chassis
            .clone();
        max_tank_abs_vy = max_tank_abs_vy.max(chassis.vel.y.abs());
        max_tank_y_dev = max_tank_y_dev.max((chassis.pos.y - ground_y).abs());
    }

    let crushed_npc = server
        .dim_world()
        .query::<&RagdollNpc>()
        .iter(server.dim_world())
        .find(|n| n.npc_id == track_npc_id)
        .unwrap()
        .clone();
    assert_eq!(
        crushed_npc.posture,
        NpcPosture::DeadCrushed,
        "rolling right track over knocked-down NPC must crush them into DeadCrushed"
    );
    assert_ne!(
        crushed_npc.destroyed_zones_mask & ZONE_BIT_HEAD,
        0,
        "rolling track over knocked-down NPC's head must set ZONE_BIT_HEAD: mask={:#04x}",
        crushed_npc.destroyed_zones_mask
    );
    assert!(
        (crushed_npc.pos.y - ground_y).abs() < 0.05 && crushed_npc.vel.length() < 0.05,
        "crushed NPC must remain pinned smoothly on ground (y ≈ -60.0): pos={:?}, vel={:?}",
        crushed_npc.pos,
        crushed_npc.vel
    );
    assert!(
        crushed_npc.impulse.is_finite() && crushed_npc.impulse.length() > 1.0,
        "head-pop crush must emit outward lateral blood/gib impulse: {:?}",
        crushed_npc.impulse
    );
    assert!(
        max_tank_abs_vy < 0.15 && max_tank_y_dev < 0.15,
        "66.8-ton Abrams must experience ZERO upward launch/hop over crushed NPC: max |vy|={max_tank_abs_vy:.4}, max |dy|={max_tank_y_dev:.4}"
    );

    // Park tank directly straddling the belly-gap NPC (x = 0.0, z = -11.5) and verify get-up timer stays paused!
    {
        let world = server.dim_world();
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == player_vid {
                v.chassis.pos = glam::DVec3::new(0.0, ground_y, -11.5);
                v.chassis.vel = glam::DVec3::ZERO;
                v.chassis.yaw_rad = 0.0;
            }
        }
    }
    let timer_before = server
        .dim_world()
        .query::<&RagdollNpc>()
        .iter(server.dim_world())
        .find(|n| n.npc_id == belly_npc_id)
        .unwrap()
        .get_up_timer_s;
    server.ticks_all(40);
    let belly_npc = server
        .dim_world()
        .query::<&RagdollNpc>()
        .iter(server.dim_world())
        .find(|n| n.npc_id == belly_npc_id)
        .unwrap()
        .clone();
    assert_eq!(
        belly_npc.posture,
        NpcPosture::KnockedDown,
        "NPC straddling center belly gap between tracks must remain KnockedDown (not crushed or standing)"
    );
    assert!(
        (belly_npc.get_up_timer_s - timer_before).abs() < 0.15,
        "get_up_timer must pause while tank hull is parked overhead: before={timer_before}, after={}",
        belly_npc.get_up_timer_s
    );
    assert!(
        (belly_npc.pos.y - ground_y).abs() < 0.05,
        "belly-straddling NPC must stay pinned on ground without jitter: {:?}",
        belly_npc.pos
    );
}

#[test]
fn ragdoll_npc_zone_diverse_shooting_and_track_runover_deaths() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_a1, _obs) = server.join_player_facing(
        DRIVER_UUID,
        "ZoneVarietyTester",
        DVec3::new(15.0, ground_y, 10.0),
        180.0,
        0.0,
    );

    let (player_vid, m829a4, coax_762) = {
        let world = server.dim_world();
        let vid = world
            .resource::<ProvingGroundState>()
            .player_vehicle_id
            .unwrap();
        let spec = world
            .resource::<VehicleCatalog>()
            .get("m1a2_sepv3_abrams")
            .unwrap();
        (
            vid,
            spec.find_shell("m829a4").unwrap().clone(),
            spec.find_shell("762x51_m80").unwrap().clone(),
        )
    };

    // Place all 4 test NPCs at known clean positions facing +Z (yaw=0 -> +X is NPC left, -X is NPC right).
    let npc_ids: Vec<u32> = {
        let world = server.dim_world();
        let mut ents: Vec<(Entity, u32)> = world
            .query::<(Entity, &RagdollNpc)>()
            .iter(world)
            .map(|(e, n)| (e, n.npc_id))
            .collect();
        ents.sort_by_key(|&(_, id)| id);
        let spots = [
            glam::DVec3::new(-12.0, ground_y, -20.0), // [0] 120mm headshot
            glam::DVec3::new(-6.0, ground_y, -20.0),  // [1] 120mm left-leg shot
            glam::DVec3::new(0.0, ground_y, -20.0),   // [2] 120mm right-arm shot
            glam::DVec3::new(1.37, ground_y, -6.0), // [3] knocked down for legs-only -> progressive head crush
        ];
        for ((ent, _), pos) in ents.iter().zip(spots.iter()) {
            if let Some(mut npc) = world.get_mut::<RagdollNpc>(*ent) {
                npc.pos = *pos;
                npc.yaw_rad = 0.0;
                npc.vel = glam::Vec3::ZERO;
                npc.posture = NpcPosture::Standing;
                npc.destroyed_zones_mask = 0;
            }
        }
        ents.into_iter().map(|(_, id)| id).collect()
    };

    // 1) 120mm APFSDS headshot at y = ground_y + 1.66 -> ZONE_BIT_HEAD ONLY (intact torso, NO cavity bits!).
    {
        let world = server.dim_world();
        world.write_message(SpawnProjectileRequest {
            owner_vehicle_id: player_vid,
            shooter_player: None,
            shell: m829a4.clone(),
            origin: glam::DVec3::new(-12.0, ground_y + 1.66, -15.0),
            dir: glam::DVec3::new(0.0, 0.0, -1.0),
            seed: 7001,
        });
        // 2) 120mm APFSDS outer left-leg shot (x = -6.0 + 0.18, y = ground_y + 0.36) -> ZONE_BIT_LEFT_LEG ONLY!
        world.write_message(SpawnProjectileRequest {
            owner_vehicle_id: player_vid,
            shooter_player: None,
            shell: m829a4.clone(),
            origin: glam::DVec3::new(-5.82, ground_y + 0.36, -15.0),
            dir: glam::DVec3::new(0.0, 0.0, -1.0),
            seed: 7002,
        });
        // 3) 120mm APFSDS right-arm shot (x = 0.0 - 0.30, y = ground_y + 1.18) -> ZONE_BIT_RIGHT_ARM ONLY!
        world.write_message(SpawnProjectileRequest {
            owner_vehicle_id: player_vid,
            shooter_player: None,
            shell: m829a4,
            origin: glam::DVec3::new(-0.30, ground_y + 1.18, -15.0),
            dir: glam::DVec3::new(0.0, 0.0, -1.0),
            seed: 7003,
        });
    }
    server.ticks_all(2);

    let find_npc = |world: &mut World, id: u32| -> RagdollNpc {
        world
            .query::<&RagdollNpc>()
            .iter(world)
            .find(|n| n.npc_id == id)
            .unwrap()
            .clone()
    };

    let head_npc = find_npc(server.dim_world(), npc_ids[0]);
    assert_eq!(head_npc.posture, NpcPosture::DeadTornOpen);
    assert_eq!(
        head_npc.destroyed_zones_mask, ZONE_BIT_HEAD,
        "120mm APFSDS headshot must decapitate cleanly without hollowing torso: mask={:#04x}",
        head_npc.destroyed_zones_mask
    );

    let leg_npc = find_npc(server.dim_world(), npc_ids[1]);
    assert_eq!(leg_npc.posture, NpcPosture::DeadTornOpen);
    assert_eq!(
        leg_npc.destroyed_zones_mask, ZONE_BIT_LEFT_LEG,
        "120mm APFSDS outer left-leg shot must sever LEFT_LEG only: mask={:#04x}",
        leg_npc.destroyed_zones_mask
    );

    let arm_npc = find_npc(server.dim_world(), npc_ids[2]);
    assert_eq!(arm_npc.posture, NpcPosture::DeadTornOpen);
    assert_eq!(
        arm_npc.destroyed_zones_mask, ZONE_BIT_RIGHT_ARM,
        "120mm APFSDS right-arm shot must sever RIGHT_ARM only: mask={:#04x}",
        arm_npc.destroyed_zones_mask
    );

    // 4) 7.62mm stomach vs leg shots produce distinct fall directions on DeadIntact!
    // Under the unified Tarkov 440 HP anatomical model, limb/stomach hits require sustained bursts to kill.
    let mut stomach_victim = RagdollNpc::new(901, glam::DVec3::new(0.0, ground_y, 0.0), 0.0);
    let mut leg_victim = RagdollNpc::new(902, glam::DVec3::new(0.0, ground_y, 0.0), 0.0);
    for _ in 0..24 {
        if stomach_victim.posture != NpcPosture::DeadIntact {
            sector0_server::npc_plugin::apply_projectile_hit_to_npc(
                &mut stomach_victim,
                &coax_762,
                glam::DVec3::new(0.0, ground_y + 0.85, 0.0),
                glam::DVec3::new(0.0, 0.0, -1.0),
                830.0,
                8001,
            );
        }
        if leg_victim.posture != NpcPosture::DeadIntact {
            sector0_server::npc_plugin::apply_projectile_hit_to_npc(
                &mut leg_victim,
                &coax_762,
                glam::DVec3::new(0.18, ground_y + 0.35, 0.0),
                glam::DVec3::new(0.0, 0.0, -1.0),
                830.0,
                8001,
            );
        }
    }
    assert_eq!(stomach_victim.posture, NpcPosture::DeadIntact);
    assert_eq!(leg_victim.posture, NpcPosture::DeadIntact);
    let dir_diff = (stomach_victim.lean_dir_rad - leg_victim.lean_dir_rad)
        .sin()
        .hypot((stomach_victim.lean_dir_rad - leg_victim.lean_dir_rad).cos() - 1.0);
    assert!(
        dir_diff > 0.5,
        "stomach vs leg 7.62mm kills must fall in distinct directions: stomach={}, leg={}",
        stomach_victim.lean_dir_rad,
        leg_victim.lean_dir_rad
    );

    // 5) Legs-only track crush: NPC #4 lies perpendicular so ONLY legs sit on right track (x=+1.37),
    //    while torso (x=+2.05) and head (x=+2.67) lie safely outside the track!
    {
        let world = server.dim_world();
        for mut n in world.query::<&mut RagdollNpc>().iter_mut(world) {
            if n.npc_id == npc_ids[3] {
                // lean_dir = +PI/2 -> dir = (+1, 0, 0): legs at x - 0.58 = +1.37, torso at +2.05, head at +2.67.
                n.pos = glam::DVec3::new(1.95, ground_y, -6.0);
                n.posture = NpcPosture::KnockedDown;
                n.lean_dir_rad = std::f32::consts::FRAC_PI_2;
                n.get_up_timer_s = 4.0;
                n.vel = glam::Vec3::ZERO;
            }
        }
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == player_vid {
                v.chassis.pos = glam::DVec3::new(0.0, ground_y, -6.0);
                v.chassis.vel = glam::DVec3::new(0.0, 0.0, -2.5);
                v.chassis.yaw_rad = 0.0;
            }
        }
    }
    server.ticks_all(2);
    let leg_crushed = find_npc(server.dim_world(), npc_ids[3]);
    assert_eq!(leg_crushed.posture, NpcPosture::DeadCrushed);
    assert_eq!(
        leg_crushed.destroyed_zones_mask,
        ZONE_BIT_LEFT_LEG | ZONE_BIT_RIGHT_LEG,
        "rolling track strictly over legs must crush legs ONLY without crushing torso or head: mask={:#04x}",
        leg_crushed.destroyed_zones_mask
    );
    let seq_after_legs = leg_crushed.event_seq;

    // Now roll right track over the same corpse's head (x = 2.67 -> shift tank x to +1.30) -> progressive head pop!
    {
        let world = server.dim_world();
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == player_vid {
                v.chassis.pos = glam::DVec3::new(1.30, ground_y, -6.0);
                v.chassis.vel = glam::DVec3::new(0.0, 0.0, -2.5);
                v.chassis.yaw_rad = 0.0;
            }
        }
    }
    server.ticks_all(2);
    let head_also_crushed = find_npc(server.dim_world(), npc_ids[3]);
    assert_ne!(
        head_also_crushed.destroyed_zones_mask & ZONE_BIT_HEAD,
        0,
        "rolling onward over the corpse's head must progressively add ZONE_BIT_HEAD: mask={:#04x}",
        head_also_crushed.destroyed_zones_mask
    );
    assert!(head_also_crushed.event_seq > seq_after_legs);
}

#[test]
fn physical_barrel_blocks_turret_rotation_against_wall_and_knocks_down_npc_and_shoves_player() {
    use sector0_medical::LifeState;
    use sector0_server::medical_plugin::PlayerMedical;

    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let wall_mid_x = f64::from(*BRICK_WALL_X_RANGE.start() + *BRICK_WALL_X_RANGE.end()) * 0.5;
    let (_driver_anchor, driver_sess) = server.join_player_facing(
        DRIVER_UUID,
        "BarrelDriver",
        DVec3::new(wall_mid_x, ground_y, f64::from(BRICK_WALL_Z) + 6.0),
        180.0,
        0.0,
    );
    let (_bystander_anchor, bystander_sess) = server.join_player(
        GUNNER2_UUID,
        "BarrelBystander",
        DVec3::new(20.0, ground_y, 20.0),
    );
    let bystander_ent = server.player_entity(bystander_sess);
    let player_vid = server
        .dim_world()
        .resource::<ProvingGroundState>()
        .player_vehicle_id
        .unwrap();

    // 1) Position Abrams parallel to the built-in 3-block brick wall (`z = BRICK_WALL_Z = -16`),
    //    facing -X (`yaw = +PI/2`) at `z = BRICK_WALL_Z + 4.0 = -12.0` (3.0 m clear of wall face
    //    at `z = -15.0`). Command turret to rotate RIGHT (-Z) straight through the brick wall!
    {
        let world = server.dim_world();
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == player_vid {
                v.chassis.pos =
                    glam::DVec3::new(wall_mid_x, ground_y, f64::from(BRICK_WALL_Z) + 4.0);
                v.chassis.vel = glam::DVec3::ZERO;
                v.chassis.yaw_rad = FRAC_PI_2;
                v.turret.yaw_rad = 0.0;
                v.turret.pitch_rad = 0.0;
            }
        }
    }

    server.send_sector0(
        driver_sess,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: player_vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(2);
    assert!(
        server
            .dim_world()
            .query::<&Vehicle>()
            .iter(server.dim_world())
            .find(|v| v.id == player_vid)
            .unwrap()
            .seats
            .contains_key("driver_main"),
        "driver must be seated before testing barrel collision"
    );

    // Aim straight into -Z (through the brick wall) for 45 ticks.
    for seq in 1..=45_u32 {
        server.send_sector0(
            driver_sess,
            &ClientMessage::VehicleInput(VehicleInputMsg {
                vehicle_id: player_vid,
                seq,
                throttle: 0.0,
                steer: 0.0,
                brake: true,
                aim_world: [
                    wall_mid_x as f32,
                    (ground_y + 1.8) as f32,
                    (BRICK_WALL_Z - 20) as f32,
                ],
                fire_primary: false,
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
                commander_aim_world: [0.0; 3],
            }),
        );
        server.ticks_all(1);
    }
    let blocked_yaw = server
        .dim_world()
        .query::<&Vehicle>()
        .iter(server.dim_world())
        .find(|v| v.id == player_vid)
        .unwrap()
        .turret
        .yaw_rad;
    // Rotating right from -X toward -Z drives `turret.yaw_rad` toward -PI/2 (-1.57); the brick
    // wall at `z = BRICK_WALL_Z` must allow initial turn then arrest the barrel before clipping!
    assert!(
        blocked_yaw < -0.10 && blocked_yaw > -0.85,
        "physical barrel must rotate into wall then STOP flush before clipping: yaw_rad={blocked_yaw:.3}"
    );

    // 2) Move Abrams to open ground (x=-20, z=0), place a standing Ragdoll NPC and unseated walking
    //    Player directly inside the barrel's left-sweep arc, and sweep turret LEFT (-X) across them!
    let npc_id = {
        let world = server.dim_world();
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == player_vid {
                v.chassis.pos = glam::DVec3::new(-20.0, ground_y, 0.0);
                v.chassis.vel = glam::DVec3::ZERO;
                v.chassis.yaw_rad = 0.0;
                v.turret = Default::default();
                v.turret.pitch_rad = -0.02;
            }
        }
        let (npc_ent, id) = world
            .query::<(Entity, &RagdollNpc)>()
            .iter(world)
            .map(|(e, n)| (e, n.npc_id))
            .min_by_key(|&(_, id)| id)
            .unwrap();
        if let Some(mut npc) = world.get_mut::<RagdollNpc>(npc_ent) {
            // Barrel sweeps left (-X) at radius ~4.5 m in front of turret pivot (-20, 0).
            npc.pos = glam::DVec3::new(-21.3, ground_y, -4.6);
            npc.vel = glam::Vec3::ZERO;
            npc.posture = NpcPosture::Standing;
            npc.destroyed_zones_mask = 0;
        }
        if let Some(mut tf) = world.get_mut::<Transform>(bystander_ent) {
            *tf = tf.with_translation(DVec3::new(-22.2, ground_y, -4.1));
        }
        id
    };
    let bystander_start = DVec3::new(-22.2, ground_y, -4.1);

    for seq in 46..=75_u32 {
        server.send_sector0(
            driver_sess,
            &ClientMessage::VehicleInput(VehicleInputMsg {
                vehicle_id: player_vid,
                seq,
                throttle: 0.0,
                steer: 0.0,
                brake: true,
                aim_world: [-45.0, (ground_y + 1.8) as f32, -2.0],
                fire_primary: false,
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
                commander_aim_world: [0.0; 3],
            }),
        );
        server.ticks_all(1);
    }

    let knocked_npc = server
        .dim_world()
        .query::<&RagdollNpc>()
        .iter(server.dim_world())
        .find(|n| n.npc_id == npc_id)
        .unwrap()
        .clone();
    assert_eq!(
        knocked_npc.posture,
        NpcPosture::KnockedDown,
        "swinging physical cannon barrel must knock down standing Ragdoll NPC: {knocked_npc:?}"
    );
    assert!(
        knocked_npc.get_up_timer_s > 2.0,
        "barrel-knocked NPC must have active 4s recovery timer: {}",
        knocked_npc.get_up_timer_s
    );

    let (bystander_pos, bystander_life) = {
        let world = server.dim_world();
        let tf = world.get::<Transform>(bystander_ent).unwrap().translation;
        let med = world
            .get::<PlayerMedical>(bystander_ent)
            .unwrap()
            .0
            .life_state;
        (tf, med)
    };
    let disp = (bystander_pos.x - bystander_start.x).hypot(bystander_pos.z - bystander_start.z);
    assert!(
        disp > 0.35,
        "swinging physical cannon barrel must shove walking player aside: disp={disp:.3}m, pos={bystander_pos:?}"
    );
    assert_eq!(
        bystander_life,
        LifeState::Alive,
        "barrel swipe must NOT 1-shot kill a healthy walking player: {bystander_life:?}"
    );
}

#[test]
fn unseated_player_survives_single_mg_bullet_and_simultaneous_coax_crows_tap() {
    use sector0_medical::{BodyZone, LifeState};
    use sector0_server::medical_plugin::PlayerMedical;

    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_target_anchor, target_sess) =
        server.join_player(GUNNER2_UUID, "MgSurvivor", DVec3::new(0.0, ground_y, -15.0));
    let target_ent = server.player_entity(target_sess);
    let (player_vid, coax_762, bmg_50) = {
        let world = server.dim_world();
        let vid = world
            .resource::<ProvingGroundState>()
            .player_vehicle_id
            .unwrap();
        let spec = world
            .resource::<VehicleCatalog>()
            .get("m1a2_sepv3_abrams")
            .unwrap();
        (
            vid,
            spec.find_shell("762x51_m80").unwrap().clone(),
            spec.find_shell("127x99_m33").unwrap().clone(),
        )
    };

    // 1) Single 7.62mm headshot -> player stays Alive!
    server.dim_world().write_message(SpawnProjectileRequest {
        owner_vehicle_id: player_vid,
        shooter_player: None,
        shell: coax_762.clone(),
        origin: glam::DVec3::new(0.0, ground_y + 1.62, -10.0),
        dir: glam::DVec3::new(0.0, 0.0, -1.0),
        seed: 9101,
    });
    server.ticks_all(2);
    let med_after_762 = server
        .dim_world()
        .get::<PlayerMedical>(target_ent)
        .unwrap()
        .0
        .clone();
    assert_eq!(
        med_after_762.life_state,
        LifeState::Alive,
        "player must survive 1 single 7.62mm headshot: {med_after_762:?}"
    );
    assert!(
        med_after_762.zone(BodyZone::Head).hp > 0.0 && med_after_762.zone(BodyZone::Head).hp < 35.0,
        "7.62mm headshot must damage Head without zeroing it: {:?}",
        med_after_762.zone(BodyZone::Head)
    );

    // 2) Reset medical state, then fire 1 single 12.7mm .50 BMG headshot -> player STILL stays Alive!
    *server
        .dim_world()
        .get_mut::<PlayerMedical>(target_ent)
        .unwrap() = PlayerMedical::default();
    server.dim_world().write_message(SpawnProjectileRequest {
        owner_vehicle_id: player_vid,
        shooter_player: None,
        shell: bmg_50.clone(),
        origin: glam::DVec3::new(0.0, ground_y + 1.62, -10.0),
        dir: glam::DVec3::new(0.0, 0.0, -1.0),
        seed: 9102,
    });
    server.ticks_all(2);
    let med_after_50 = server
        .dim_world()
        .get::<PlayerMedical>(target_ent)
        .unwrap()
        .0
        .clone();
    assert_eq!(
        med_after_50.life_state,
        LifeState::Alive,
        "player must survive 1 single 12.7mm headshot: {med_after_50:?}"
    );

    // 3) Reset medical state, then fire simultaneous Coax 7.62 + CROWS 12.7 Thorax volley -> STILL Alive!
    *server
        .dim_world()
        .get_mut::<PlayerMedical>(target_ent)
        .unwrap() = PlayerMedical::default();
    {
        let world = server.dim_world();
        world.write_message(SpawnProjectileRequest {
            owner_vehicle_id: player_vid,
            shooter_player: None,
            shell: coax_762.clone(),
            origin: glam::DVec3::new(0.0, ground_y + 1.20, -10.0),
            dir: glam::DVec3::new(0.0, 0.0, -1.0),
            seed: 9103,
        });
        world.write_message(SpawnProjectileRequest {
            owner_vehicle_id: player_vid,
            shooter_player: None,
            shell: bmg_50,
            origin: glam::DVec3::new(0.0, ground_y + 1.20, -10.0),
            dir: glam::DVec3::new(0.0, 0.0, -1.0),
            seed: 9104,
        });
    }
    server.ticks_all(2);
    let med_after_tap = server
        .dim_world()
        .get::<PlayerMedical>(target_ent)
        .unwrap()
        .0
        .clone();
    assert_eq!(
        med_after_tap.life_state,
        LifeState::Alive,
        "player must survive a single simultaneous Coax 7.62 + CROWS 12.7 Thorax tap: {med_after_tap:?}"
    );

    // 4) Sustained 7.62mm burst eventually downs the player (proving damage still accumulates).
    for i in 0..4 {
        server.dim_world().write_message(SpawnProjectileRequest {
            owner_vehicle_id: player_vid,
            shooter_player: None,
            shell: coax_762.clone(),
            origin: glam::DVec3::new(0.0, ground_y + 1.20, -10.0),
            dir: glam::DVec3::new(0.0, 0.0, -1.0),
            seed: 9110 + i,
        });
        server.ticks_all(2);
    }
    let med_after_burst = server
        .dim_world()
        .get::<PlayerMedical>(target_ent)
        .unwrap()
        .0
        .clone();
    assert_ne!(
        med_after_burst.life_state,
        LifeState::Alive,
        "sustained MG burst must eventually down/kill the player: {med_after_burst:?}"
    );
}

#[test]
fn honest_ammo_switch_fires_chambered_shell_then_loads_queued_and_decrements_per_slot_counts() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_anchor, driver) = server.join_player_facing(
        DRIVER_UUID,
        "AmmoTester",
        DVec3::new(0.0, ground_y, 12.0),
        180.0,
        0.0,
    );
    let player_vid = server
        .dim_world()
        .resource::<ProvingGroundState>()
        .player_vehicle_id
        .unwrap();
    server.send_sector0(
        driver,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: player_vid,
            seat_id: "driver_main".into(),
        }),
    );
    let init_pkts = server.ticks_all(2);
    let init_state = decode_sector0_packets(&init_pkts)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::VehicleState(s) if s.vehicle_id == player_vid => Some(s),
            _ => None,
        })
        .next_back()
        .unwrap();
    assert_eq!(init_state.loaded_ammo_slot, 0);
    assert_eq!(init_state.selected_ammo_slot, 0);
    assert_eq!(init_state.per_slot_ammo, vec![24, 10, 8]);

    // Queue slot 1 (m830a1 HEAT) WITHOUT firing yet -> loaded_ammo_slot must STAY 0!
    let aim = [0.0_f32, GROUND_SURFACE_Y as f32 + 2.0, -200.0];
    server.send_sector0(
        driver,
        &ClientMessage::VehicleInput(VehicleInputMsg {
            vehicle_id: player_vid,
            seq: 1,
            throttle: 0.0,
            steer: 0.0,
            brake: true,
            aim_world: aim,
            fire_primary: false,
            fire_secondary: false,
            selected_ammo_slot: 1,
            headlights_on: false,
            stabilizer_on: true,
            optic_mode: OpticMode::Normal,
            optic_zoom_index: 0,
            repair_requested: false,
            ess_on: false,
            ir_spotlight_on: false,
            hunter_killer_active: false,
            commander_slew_requested: false,
            commander_aim_world: [0.0; 3],
        }),
    );
    let queued_pkts = server.ticks_all(2);
    let queued_state = decode_sector0_packets(&queued_pkts)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::VehicleState(s) if s.vehicle_id == player_vid => Some(s),
            _ => None,
        })
        .next_back()
        .unwrap();
    assert_eq!(queued_state.selected_ammo_slot, 1);
    assert_eq!(
        queued_state.loaded_ammo_slot, 0,
        "switching ammo slot must NOT magically swap the chambered shell before firing"
    );

    // Fire shot #1 -> MUST discharge chambered slot 0 (`m829a4`) and decrement slot 0 count (24 -> 23)!
    server.send_sector0(
        driver,
        &ClientMessage::VehicleInput(VehicleInputMsg {
            vehicle_id: player_vid,
            seq: 2,
            throttle: 0.0,
            steer: 0.0,
            brake: true,
            aim_world: aim,
            fire_primary: true,
            fire_secondary: false,
            selected_ammo_slot: 1,
            headlights_on: false,
            stabilizer_on: true,
            optic_mode: OpticMode::Normal,
            optic_zoom_index: 0,
            repair_requested: false,
            ess_on: false,
            ir_spotlight_on: false,
            hunter_killer_active: false,
            commander_slew_requested: false,
            commander_aim_world: [0.0; 3],
        }),
    );
    let shot1_pkts = server.ticks_all(2);
    let shot1_shell = decode_sector0_packets(&shot1_pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::ProjectileSpawn(p) if p.owner_vehicle_id == player_vid => {
                Some(p.shell_id)
            }
            _ => None,
        })
        .expect("shot 1 must spawn projectile");
    assert_eq!(shot1_shell, "m829a4");

    // Release trigger and wait for 6.0 s reload (125 ticks = 6.25 s) -> slot 1 (`m830a1`) is now chambered!
    server.send_sector0(
        driver,
        &ClientMessage::VehicleInput(VehicleInputMsg {
            vehicle_id: player_vid,
            seq: 3,
            throttle: 0.0,
            steer: 0.0,
            brake: true,
            aim_world: aim,
            fire_primary: false,
            fire_secondary: false,
            selected_ammo_slot: 1,
            headlights_on: false,
            stabilizer_on: true,
            optic_mode: OpticMode::Normal,
            optic_zoom_index: 0,
            repair_requested: false,
            ess_on: false,
            ir_spotlight_on: false,
            hunter_killer_active: false,
            commander_slew_requested: false,
            commander_aim_world: [0.0; 3],
        }),
    );
    let reloaded_pkts = server.ticks_all(125);
    let reloaded_state = decode_sector0_packets(&reloaded_pkts)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::VehicleState(s) if s.vehicle_id == player_vid => Some(s),
            _ => None,
        })
        .next_back()
        .unwrap();
    assert_eq!(reloaded_state.loaded_ammo_slot, 1);
    assert_eq!(reloaded_state.per_slot_ammo, vec![23, 10, 8]);

    // Fire shot #2 -> MUST fire `m830a1` and decrement slot 1 (10 -> 9).
    server.send_sector0(
        driver,
        &ClientMessage::VehicleInput(VehicleInputMsg {
            vehicle_id: player_vid,
            seq: 4,
            throttle: 0.0,
            steer: 0.0,
            brake: true,
            aim_world: aim,
            fire_primary: true,
            fire_secondary: false,
            selected_ammo_slot: 1,
            headlights_on: false,
            stabilizer_on: true,
            optic_mode: OpticMode::Normal,
            optic_zoom_index: 0,
            repair_requested: false,
            ess_on: false,
            ir_spotlight_on: false,
            hunter_killer_active: false,
            commander_slew_requested: false,
            commander_aim_world: [0.0; 3],
        }),
    );
    let shot2_pkts = server.ticks_all(2);
    let shot2_shell = decode_sector0_packets(&shot2_pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::ProjectileSpawn(p) if p.owner_vehicle_id == player_vid => {
                Some(p.shell_id)
            }
            _ => None,
        })
        .expect("shot 2 must spawn projectile");
    assert_eq!(shot2_shell, "m830a1");
}

#[test]
fn mg_belt_depletes_triggers_timed_reload_and_resumes_from_reserve() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_anchor, driver) = server.join_player_facing(
        DRIVER_UUID,
        "MgTester",
        DVec3::new(0.0, ground_y, 12.0),
        180.0,
        0.0,
    );
    let player_vid = server
        .dim_world()
        .resource::<ProvingGroundState>()
        .player_vehicle_id
        .unwrap();
    server.send_sector0(
        driver,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: player_vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(2);

    // Pre-drain roof CROWS MG belt (index 2) to 2 rounds remaining; coax MG (index 1) must stay disabled & untouched.
    {
        let world = server.dim_world();
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == player_vid {
                assert_eq!(v.mg_mag_ammo.get(1).copied(), Some(200));
                assert_eq!(v.mg_mag_ammo.get(2).copied(), Some(100));
                assert_eq!(v.mg_reserve_ammo.get(2).copied(), Some(400));
                v.mg_mag_ammo[2] = 2;
            }
        }
    }

    let aim = [0.0_f32, GROUND_SURFACE_Y as f32 + 2.0, -150.0];
    server.send_sector0(
        driver,
        &ClientMessage::VehicleInput(VehicleInputMsg {
            vehicle_id: player_vid,
            seq: 1,
            throttle: 0.0,
            steer: 0.0,
            brake: true,
            aim_world: aim,
            fire_primary: false,
            fire_secondary: true,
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
            commander_aim_world: [0.0; 3],
        }),
    );
    let drain_pkts = server.ticks_all(14);
    let drain_msgs = decode_sector0_packets(&drain_pkts);
    assert!(
        !drain_msgs.iter().any(|m| matches!(
            m,
            ServerMessage::ProjectileSpawn(p)
                if p.owner_vehicle_id == player_vid && p.shell_id == "762x51_m80"
        )),
        "barrel-side coax MG must NEVER fire on fire_secondary"
    );
    let mid_state = drain_msgs
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::VehicleState(s) if s.vehicle_id == player_vid => Some(s),
            _ => None,
        })
        .next_back()
        .unwrap();
    assert_eq!(mid_state.mg_mag_ammo[1], 200, "coax ammo must remain completely untouched");
    assert_eq!(mid_state.mg_mag_ammo[2], 0, "roof CROWS belt should hit 0");
    assert!(
        mid_state.mg_reload_progress[2] > 0.0 && mid_state.mg_reload_progress[2] < 1.0,
        "roof CROWS belt must be actively reloading: {:?}",
        mid_state.mg_reload_progress
    );

    // Wait 6.5 s (130 ticks) for 6.0 s CROWS belt reload to complete from reserve.
    server.send_sector0(
        driver,
        &ClientMessage::VehicleInput(VehicleInputMsg {
            vehicle_id: player_vid,
            seq: 2,
            throttle: 0.0,
            steer: 0.0,
            brake: true,
            aim_world: aim,
            fire_primary: false,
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
            commander_aim_world: [0.0; 3],
        }),
    );
    let done_pkts = server.ticks_all(130);
    let done_state = decode_sector0_packets(&done_pkts)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::VehicleState(s) if s.vehicle_id == player_vid => Some(s),
            _ => None,
        })
        .next_back()
        .unwrap();
    assert_eq!(done_state.mg_mag_ammo[2], 100);
    assert_eq!(done_state.mg_reserve_ammo[2], 300);
    assert_eq!(done_state.mg_reload_progress[2], 0.0);
}

#[test]
fn lrf_ping_auto_zeroes_cannon_elevation_and_ess_spawns_non_thermal_smoke() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_anchor, driver) = server.join_player_facing(
        DRIVER_UUID,
        "FcsTester",
        DVec3::new(0.0, ground_y, 12.0),
        180.0,
        0.0,
    );
    let player_vid = server
        .dim_world()
        .resource::<ProvingGroundState>()
        .player_vehicle_id
        .unwrap();
    server.send_sector0(
        driver,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: player_vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(2);

    // Aim horizontally at Target Abrams (~50m away) and let gun settle without zeroing.
    let target_aim = [
        TARGET_ABRAMS_SPAWN[0] as f32,
        TARGET_ABRAMS_SPAWN[1] as f32 + 1.5,
        TARGET_ABRAMS_SPAWN[2] as f32,
    ];
    for seq in 1..=12 {
        server.send_sector0(
            driver,
            &ClientMessage::VehicleInput(VehicleInputMsg {
                vehicle_id: player_vid,
                seq,
                throttle: 0.0,
                steer: 0.0,
                brake: true,
                aim_world: target_aim,
                fire_primary: false,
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
                commander_aim_world: [0.0; 3],
            }),
        );
        server.ticks_all(1);
    }
    let pitch_before = {
        let world = server.dim_world();
        world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == player_vid)
            .unwrap()
            .turret
            .pitch_rad
    };

    // Load slow HE (820 m/s) directly and fire LRF at a far ground range (~600 m) to observe clear FCS auto-elevation.
    {
        let world = server.dim_world();
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == player_vid {
                v.loaded_ammo_slot = 2;
                v.selected_ammo_slot = 2;
            }
        }
    }
    server.send_sector0(
        driver,
        &ClientMessage::LrfPing(sector0_protocol::messages::LrfPingMsg {
            vehicle_id: player_vid,
            aim_world: [0.0, GROUND_SURFACE_Y as f32 + 1.0, -600.0],
        }),
    );
    let lrf_pkts = server.ticks_all(1);
    // Force a clean 800m FCS zero if terrain isn't loaded at -600m, or check real measured distance.
    let lrf_state = decode_sector0_packets(&lrf_pkts)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::VehicleState(s) if s.vehicle_id == player_vid => Some(s),
            _ => None,
        })
        .next_back()
        .unwrap();
    // Ping Target Abrams directly (~40m) and verify lrf_zero_m matches lrf_distance_m AND RangeMeasured cue emitted!
    server.send_sector0(
        driver,
        &ClientMessage::LrfPing(sector0_protocol::messages::LrfPingMsg {
            vehicle_id: player_vid,
            aim_world: target_aim,
        }),
    );
    let tgt_lrf_pkts = server.ticks_all(2);
    let decoded_tgt = decode_sector0_packets(&tgt_lrf_pkts);
    let tgt_state = decoded_tgt
        .iter()
        .filter_map(|m| match m {
            ServerMessage::VehicleState(s) if s.vehicle_id == player_vid => Some(s),
            _ => None,
        })
        .next_back()
        .unwrap();
    assert!(tgt_state.lrf_distance_m.is_some());
    assert_eq!(tgt_state.lrf_zero_m, tgt_state.lrf_distance_m);
    assert!(decoded_tgt.iter().any(|m| matches!(
        m,
        ServerMessage::VehicleCue(c)
            if c.vehicle_id == player_vid
                && c.kind == sector0_protocol::messages::VehicleCueKind::CrewVoice(
                    sector0_protocol::messages::CrewVoiceKind::RangeMeasured
                )
    )));
    // Set 900m zero to check clear positive FCS elevation above pitch_before.
    let _ = lrf_state;
    {
        let world = server.dim_world();
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == player_vid {
                v.lrf_zero_m = Some(900.0);
            }
        }
    }
    for seq in 20..=30 {
        server.send_sector0(
            driver,
            &ClientMessage::VehicleInput(VehicleInputMsg {
                vehicle_id: player_vid,
                seq,
                throttle: 0.0,
                steer: 0.0,
                brake: true,
                aim_world: target_aim,
                fire_primary: false,
                fire_secondary: false,
                selected_ammo_slot: 2,
                headlights_on: false,
                stabilizer_on: true,
                optic_mode: OpticMode::Normal,
                optic_zoom_index: 0,
                repair_requested: false,
                ess_on: true,
                ir_spotlight_on: false,
                hunter_killer_active: false,
                commander_slew_requested: false,
                commander_aim_world: [0.0; 3],
            }),
        );
        server.ticks_all(1);
    }
    let ess_pkts = server.ticks_all(15);
    let pitch_after = {
        let world = server.dim_world();
        world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == player_vid)
            .unwrap()
            .turret
            .pitch_rad
    };
    let expected_elev =
        sector0_vehicle_physics::compute_ballistic_elevation_rad(900.0, 1140.0, 9.81);
    assert!(
        ((pitch_after - pitch_before) - expected_elev).abs() < 0.001,
        "LRF FCS zeroing for 900m M908 HE (1140 m/s) must elevate cannon by ~{expected_elev:.4} rad: before={pitch_before:.4} after={pitch_after:.4}"
    );
    let ess_decoded = decode_sector0_packets(&ess_pkts);
    assert!(
        ess_decoded.iter().any(|m| matches!(
            m,
            ServerMessage::SmokeCloud(c) if c.vehicle_id == player_vid && !c.blocks_thermal
        )),
        "ESS active must spawn non-thermal exhaust SmokeCloud (blocks_thermal=false)"
    );
    assert!(
        ess_decoded.iter().any(|m| matches!(
            m,
            ServerMessage::VehicleState(s)
                if s.vehicle_id == player_vid
                    && (s.flags & sector0_protocol::messages::FLAG_ESS_ACTIVE) != 0
        )),
        "VehicleState must report FLAG_ESS_ACTIVE while ESS is enabled"
    );
}

#[test]
fn hunter_killer_holds_main_turret_until_commander_slew_command() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_anchor, driver) = server.join_player_facing(
        DRIVER_UUID,
        "HkTester",
        DVec3::new(0.0, ground_y, 12.0),
        180.0,
        0.0,
    );
    let player_vid = server
        .dim_world()
        .resource::<ProvingGroundState>()
        .player_vehicle_id
        .unwrap();
    server.send_sector0(
        driver,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: player_vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(2);

    // Enter Hunter-Killer mode while aiming straight ahead (-Z), then look 90 deg right (+X) WITHOUT slewing.
    let right_aim = [100.0_f32, GROUND_SURFACE_Y as f32 + 2.0, 0.0];
    for seq in 1..=10 {
        server.send_sector0(
            driver,
            &ClientMessage::VehicleInput(VehicleInputMsg {
                vehicle_id: player_vid,
                seq,
                throttle: 0.0,
                steer: 0.0,
                brake: true,
                aim_world: right_aim,
                fire_primary: false,
                fire_secondary: false,
                selected_ammo_slot: 0,
                headlights_on: false,
                stabilizer_on: true,
                optic_mode: OpticMode::Normal,
                optic_zoom_index: 0,
                repair_requested: false,
                ess_on: false,
                ir_spotlight_on: false,
                hunter_killer_active: true,
                commander_slew_requested: false,
                commander_aim_world: right_aim,
            }),
        );
        server.ticks_all(1);
    }
    let yaw_held = {
        let world = server.dim_world();
        world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == player_vid)
            .unwrap()
            .turret
            .yaw_rad
    };
    assert!(
        yaw_held.abs() < 0.08,
        "Hunter-Killer mode must hold main turret azimuth when commander scans right without slewing, yaw={yaw_held:.3}"
    );

    // Now pulse commander_slew_requested toward right_aim (+X) -> turret must slew strongly right (-yaw)!
    for seq in 11..=35 {
        server.send_sector0(
            driver,
            &ClientMessage::VehicleInput(VehicleInputMsg {
                vehicle_id: player_vid,
                seq,
                throttle: 0.0,
                steer: 0.0,
                brake: true,
                aim_world: right_aim,
                fire_primary: false,
                fire_secondary: false,
                selected_ammo_slot: 0,
                headlights_on: false,
                stabilizer_on: true,
                optic_mode: OpticMode::Normal,
                optic_zoom_index: 0,
                repair_requested: false,
                ess_on: false,
                ir_spotlight_on: false,
                hunter_killer_active: true,
                commander_slew_requested: seq == 11,
                commander_aim_world: right_aim,
            }),
        );
        server.ticks_all(1);
    }
    let yaw_slewed = {
        let world = server.dim_world();
        world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == player_vid)
            .unwrap()
            .turret
            .yaw_rad
    };
    assert!(
        yaw_slewed < -0.5,
        "commander_slew_requested must slew main turret onto commander_aim_world (+X -> negative yaw), yaw={yaw_slewed:.3}"
    );
}

#[test]
fn ruptured_barrel_misfires_until_field_repair_restores_barrel_and_tracks() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_anchor, driver) = server.join_player_facing(
        DRIVER_UUID,
        "RepairTester",
        DVec3::new(0.0, ground_y, 12.0),
        180.0,
        0.0,
    );
    let player_vid = server
        .dim_world()
        .resource::<ProvingGroundState>()
        .player_vehicle_id
        .unwrap();
    server.send_sector0(
        driver,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: player_vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(2);

    // Destroy cannon barrel and left track via `/s0 hit`.
    server.send_command(driver, "s0 hit barrel_tube 200");
    server.send_command(driver, "s0 hit left_track 250");
    let dmg_pkts = server.ticks_all(2);
    let dmg_state = decode_sector0_packets(&dmg_pkts)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::VehicleState(s) if s.vehicle_id == player_vid => Some(s),
            _ => None,
        })
        .next_back()
        .unwrap();
    assert_ne!(
        dmg_state.flags & sector0_protocol::messages::FLAG_BARREL_RUPTURED,
        0,
        "destroyed barrel_tube must set FLAG_BARREL_RUPTURED"
    );

    // Attempt to fire with ruptured barrel -> shell spawns at ~0.15x velocity and damages Breech (-45 HP)!
    let breech_before = {
        let world = server.dim_world();
        world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == player_vid)
            .unwrap()
            .damage
            .find_module("breech")
            .unwrap()
            .hp
    };
    let aim = [0.0_f32, GROUND_SURFACE_Y as f32 + 2.0, -200.0];
    server.send_sector0(
        driver,
        &ClientMessage::VehicleInput(VehicleInputMsg {
            vehicle_id: player_vid,
            seq: 1,
            throttle: 0.0,
            steer: 0.0,
            brake: true,
            aim_world: aim,
            fire_primary: true,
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
            commander_aim_world: [0.0; 3],
        }),
    );
    let misfire_pkts = server.ticks_all(2);
    let misfire_proj = decode_sector0_packets(&misfire_pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::ProjectileSpawn(p) if p.owner_vehicle_id == player_vid => Some(p),
            _ => None,
        })
        .expect("ruptured barrel misfire should still spawn low-velocity projectile");
    let misfire_speed = glam::Vec3::from_array(misfire_proj.velocity).length();
    assert!(
        misfire_speed < 400.0,
        "ruptured barrel misfire must fire at ~0.15x velocity (<400 m/s), got {misfire_speed:.1}"
    );
    let breech_after = {
        let world = server.dim_world();
        world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == player_vid)
            .unwrap()
            .damage
            .find_module("breech")
            .unwrap()
            .hp
    };
    assert!(
        (breech_before - breech_after - 45.0).abs() < 1.0,
        "ruptured barrel misfire must deal 45 self-damage to breech: before={breech_before} after={breech_after}"
    );

    // Engage field repair (`repair_requested = true`) while stopped -> FLAG_REPAIRING set, progress climbs,
    // and completes restoring barrel & track to operational >= 65% HP!
    server.send_sector0(
        driver,
        &ClientMessage::VehicleInput(VehicleInputMsg {
            vehicle_id: player_vid,
            seq: 2,
            throttle: 0.0,
            steer: 0.0,
            brake: true,
            aim_world: aim,
            fire_primary: false,
            fire_secondary: false,
            selected_ammo_slot: 0,
            headlights_on: false,
            stabilizer_on: true,
            optic_mode: OpticMode::Normal,
            optic_zoom_index: 0,
            repair_requested: true,
            ess_on: false,
            ir_spotlight_on: false,
            hunter_killer_active: false,
            commander_slew_requested: false,
            commander_aim_world: [0.0; 3],
        }),
    );
    let rep_start_pkts = server.ticks_all(5);
    let rep_start_decoded = decode_sector0_packets(&rep_start_pkts);
    let mid_rep = rep_start_decoded
        .iter()
        .filter_map(|m| match m {
            ServerMessage::VehicleState(s) if s.vehicle_id == player_vid => Some(s),
            _ => None,
        })
        .next_back()
        .unwrap();
    assert_ne!(
        mid_rep.flags & sector0_protocol::messages::FLAG_REPAIRING,
        0
    );
    assert!(mid_rep.repair_progress > 0.0 && mid_rep.repair_progress < 1.0);
    assert!(rep_start_decoded.iter().any(|m| matches!(
        m,
        ServerMessage::VehicleCue(c)
            if c.kind == sector0_protocol::messages::VehicleCueKind::CrewVoice(
                sector0_protocol::messages::CrewVoiceKind::RepairStarted
            )
    )));

    // Wait up to 26 s (520 ticks) for field repair completion (3 damaged modules -> 22 s).
    let rep_done_pkts = server.ticks_all(480);
    let rep_done_decoded = decode_sector0_packets(&rep_done_pkts);
    let done_state = rep_done_decoded
        .iter()
        .filter_map(|m| match m {
            ServerMessage::VehicleState(s) if s.vehicle_id == player_vid => Some(s),
            _ => None,
        })
        .next_back()
        .unwrap();
    assert_eq!(
        done_state.flags & sector0_protocol::messages::FLAG_REPAIRING,
        0
    );
    assert_eq!(
        done_state.flags & sector0_protocol::messages::FLAG_BARREL_RUPTURED,
        0,
        "field repair must clear FLAG_BARREL_RUPTURED"
    );
    assert!(rep_done_decoded.iter().any(|m| matches!(
        m,
        ServerMessage::VehicleCue(c)
            if c.kind == sector0_protocol::messages::VehicleCueKind::CrewVoice(
                sector0_protocol::messages::CrewVoiceKind::RepairDone
            )
    )));
    let track_ok = {
        let world = server.dim_world();
        let v = world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == player_vid)
            .unwrap();
        let t = v.damage.find_module("left_track").unwrap();
        !t.destroyed && t.hp >= t.max_hp * 0.64
    };
    assert!(
        track_ok,
        "field repair must restore broken left_track to >= 65% HP"
    );
}

#[test]
fn moving_cancels_field_repair_and_armor_hits_broadcast_bone_local_hit_decals_and_cues() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_anchor, driver) = server.join_player_facing(
        DRIVER_UUID,
        "DecalTester",
        DVec3::new(0.0, ground_y, 12.0),
        180.0,
        0.0,
    );
    let (player_vid, target_vid, heat_shell) = {
        let world = server.dim_world();
        let pg = world.resource::<ProvingGroundState>();
        let spec = world
            .resource::<VehicleCatalog>()
            .get("m1a2_sepv3_abrams")
            .unwrap();
        (
            pg.player_vehicle_id.unwrap(),
            pg.target_vehicle_id.unwrap(),
            spec.find_shell("m830a1").unwrap().clone(),
        )
    };
    server.send_sector0(
        driver,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: player_vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(2);

    // 1) Damage engine below 65%, start field repair, verify WASD locks movement without cancelling
    //    repair, then press R again (repair_requested = false) to cancel repair and restore driving!
    server.send_command(driver, "s0 hit engine 140");
    server.ticks_all(1);
    let (engine_hp_before, pos_before_wasd) = {
        let world = server.dim_world();
        let v = world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == player_vid)
            .unwrap();
        (v.damage.find_module("engine").unwrap().hp, v.chassis.pos)
    };
    let aim = [0.0_f32, GROUND_SURFACE_Y as f32 + 2.0, -200.0];
    server.send_sector0(
        driver,
        &ClientMessage::VehicleInput(VehicleInputMsg {
            vehicle_id: player_vid,
            seq: 1,
            throttle: 0.0,
            steer: 0.0,
            brake: true,
            aim_world: aim,
            fire_primary: false,
            fire_secondary: false,
            selected_ammo_slot: 0,
            headlights_on: false,
            stabilizer_on: true,
            optic_mode: OpticMode::Normal,
            optic_zoom_index: 0,
            repair_requested: true,
            ess_on: false,
            ir_spotlight_on: false,
            hunter_killer_active: false,
            commander_slew_requested: false,
            commander_aim_world: [0.0; 3],
        }),
    );
    let repairing_pkts = server.ticks_all(4);
    assert!(
        decode_sector0_packets(&repairing_pkts)
            .iter()
            .any(|m| matches!(
                m,
                ServerMessage::VehicleState(s)
                    if s.vehicle_id == player_vid
                        && (s.flags & sector0_protocol::messages::FLAG_REPAIRING) != 0
            ))
    );

    // Holding WASD during active repair must NOT move the vehicle and must NOT cancel repair!
    server.send_sector0(
        driver,
        &ClientMessage::VehicleInput(VehicleInputMsg {
            vehicle_id: player_vid,
            seq: 2,
            throttle: 1.0,
            steer: 0.5,
            brake: false,
            aim_world: aim,
            fire_primary: false,
            fire_secondary: false,
            selected_ammo_slot: 0,
            headlights_on: false,
            stabilizer_on: true,
            optic_mode: OpticMode::Normal,
            optic_zoom_index: 0,
            repair_requested: true,
            ess_on: false,
            ir_spotlight_on: false,
            hunter_killer_active: false,
            commander_slew_requested: false,
            commander_aim_world: [0.0; 3],
        }),
    );
    let wasd_pkts = server.ticks_all(10);
    let wasd_state = decode_sector0_packets(&wasd_pkts)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::VehicleState(s) if s.vehicle_id == player_vid => Some(s),
            _ => None,
        })
        .next_back()
        .unwrap();
    assert_ne!(
        wasd_state.flags & sector0_protocol::messages::FLAG_REPAIRING,
        0,
        "WASD input during active repair must NOT cancel field repair"
    );
    let pos_during_repair = {
        let world = server.dim_world();
        world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == player_vid)
            .unwrap()
            .chassis
            .pos
    };
    let drift_during_repair = (pos_during_repair - pos_before_wasd).length();
    assert!(
        drift_during_repair < 0.05,
        "vehicle must stay physically locked during active repair despite WASD, moved {drift_during_repair:.3} m"
    );

    // Pressing R again (repair_requested = false) immediately cancels repair without leaking HP and restores driving!
    server.send_sector0(
        driver,
        &ClientMessage::VehicleInput(VehicleInputMsg {
            vehicle_id: player_vid,
            seq: 3,
            throttle: 1.0,
            steer: 0.0,
            brake: false,
            aim_world: aim,
            fire_primary: false,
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
            commander_aim_world: [0.0; 3],
        }),
    );
    let cancelled_pkts = server.ticks_all(15);
    let cancelled_state = decode_sector0_packets(&cancelled_pkts)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::VehicleState(s) if s.vehicle_id == player_vid => Some(s),
            _ => None,
        })
        .next_back()
        .unwrap();
    assert_eq!(
        cancelled_state.flags & sector0_protocol::messages::FLAG_REPAIRING,
        0,
        "untoggling repair (repair_requested = false) must immediately cancel field repair"
    );
    let (engine_hp_after, pos_after_cancel) = {
        let world = server.dim_world();
        let v = world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == player_vid)
            .unwrap();
        (v.damage.find_module("engine").unwrap().hp, v.chassis.pos)
    };
    assert_eq!(
        engine_hp_after, engine_hp_before,
        "cancelled repair must NOT leak partial HP"
    );
    let driven_dist = (pos_after_cancel - pos_before_wasd).length();
    assert!(
        driven_dist > 0.25,
        "cancelling field repair must restore driving mobility, only moved {driven_dist:.3} m"
    );

    // 2) Fire HEAT into Target Abrams side ERA skirt -> broadcasts VehicleHitDecal, EraDetonate cue, and shooter CrewVoice!
    let target_pos = {
        let world = server.dim_world();
        world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == target_vid)
            .unwrap()
            .chassis
            .pos
    };
    // Target Abrams faces +X (yaw = +FRAC_PI_2), so its left/right flanks face -Z / +Z!
    server.dim_world().write_message(SpawnProjectileRequest {
        owner_vehicle_id: player_vid,
        shooter_player: Some(driver),
        shell: heat_shell,
        origin: glam::DVec3::new(target_pos.x - 0.75, target_pos.y + 0.90, target_pos.z + 5.0),
        dir: glam::DVec3::new(0.0, 0.0, -1.0),
        seed: 7701,
    });
    let impact_pkts = server.ticks_all(3);
    let decoded = decode_sector0_packets(&impact_pkts);
    assert!(
        decoded.iter().any(|m| matches!(
            m,
            ServerMessage::VehicleHitDecal(d) if d.vehicle_id == target_vid && !d.parent_bone.is_empty()
        )),
        "tank armor impact must broadcast bone-local VehicleHitDecal"
    );
    assert!(
        decoded.iter().any(|m| matches!(
            m,
            ServerMessage::VehicleCue(c)
                if c.vehicle_id == target_vid
                    && c.kind == sector0_protocol::messages::VehicleCueKind::EraDetonate
        )),
        "HEAT impact on ERA must broadcast EraDetonate cue"
    );
    assert!(
        decoded.iter().any(|m| matches!(
            m,
            ServerMessage::VehicleCue(c)
                if matches!(c.kind, sector0_protocol::messages::VehicleCueKind::CrewVoice(_))
        )),
        "armor impact must emit CrewVoice cue to shooter"
    );
}

#[test]
fn barrel_held_against_wall_emits_single_thud_without_turret_jitter() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_a1, driver) = server.join_player_facing(
        DRIVER_UUID,
        "WallThud",
        DVec3::new(0.0, ground_y, 12.0),
        180.0,
        0.0,
    );
    let player_vid = server
        .dim_world()
        .resource::<ProvingGroundState>()
        .player_vehicle_id
        .unwrap();
    let tank_pos = {
        let world = server.dim_world();
        world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == player_vid)
            .unwrap()
            .chassis
            .pos
    };

    // Place a solid brick/stone wall right to the left-front of the barrel (+X side, z ahead of tank).
    let stone_id = server
        .blocks_resource()
        .default_state("minecraft:stone")
        .unwrap();
    {
        let world = server.dim_world();
        let dim = world
            .query_filtered::<Entity, With<WorldDim>>()
            .single(world)
            .unwrap();
        let wall_x = (tank_pos.x - 1.6).floor() as i32;
        let z0 = (tank_pos.z - 6.5).floor() as i32;
        let z1 = (tank_pos.z - 2.0).floor() as i32;
        for z in z0..=z1 {
            for dy in 0..=4 {
                world.write_message(mcrs_minecraft_engine_world::block_update::BlockSetRequest {
                    dimension: dim,
                    pos: BlockPos::new(wall_x, GROUND_SURFACE_Y + dy, z),
                    new_state: stone_id,
                    flags: mcrs_minecraft_simulation::BlockUpdateFlags::CLIENTS,
                    recursion_left: 0,
                });
            }
        }
    }
    server.ticks_all(2);

    server.send_sector0(
        driver,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: player_vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(2);

    // Continuously aim through the wall for 45 ticks (2.25 s, well past 6x cooldown intervals!).
    let aim_into_wall = [
        (tank_pos.x - 20.0) as f32,
        (tank_pos.y + 2.0) as f32,
        (tank_pos.z - 4.0) as f32,
    ];
    let mut thud_count = 0usize;
    let mut yaw_samples: Vec<f32> = Vec::new();
    for seq in 1..=45_u32 {
        server.send_sector0(
            driver,
            &ClientMessage::VehicleInput(VehicleInputMsg {
                vehicle_id: player_vid,
                seq,
                throttle: 0.0,
                steer: 0.0,
                brake: true,
                aim_world: aim_into_wall,
                fire_primary: false,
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
                commander_aim_world: aim_into_wall,
            }),
        );
        let pkts = server.ticks_all(1);
        for msg in decode_sector0_packets(&pkts) {
            if let ServerMessage::VehicleCue(c) = msg
                && c.vehicle_id == player_vid
                && c.kind == sector0_protocol::messages::VehicleCueKind::BarrelBlockThud
            {
                thud_count += 1;
            }
        }
        let world = server.dim_world();
        let yaw = world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == player_vid)
            .unwrap()
            .turret
            .yaw_rad;
        yaw_samples.push(yaw);
    }

    assert_eq!(
        thud_count, 1,
        "holding barrel pressed against a wall for 2.25s must emit exactly ONE impact thud, got {thud_count}"
    );
    // After settling against the wall (last 20 ticks), turret yaw must not jitter/oscillate!
    let tail = &yaw_samples[25..];
    let min_yaw = tail.iter().copied().fold(f32::INFINITY, f32::min);
    let max_yaw = tail.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    assert!(
        (max_yaw - min_yaw) < 0.008,
        "turret held against wall must not jitter: min_yaw={min_yaw:.4}, max_yaw={max_yaw:.4}"
    );
}

#[test]
fn rcws_elevates_above_roof_doghouse_and_inhibits_self_fire() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_a1, gunner) = server.join_player_facing(
        DRIVER_UUID,
        "RcwsSafe",
        DVec3::new(0.0, ground_y, 12.0),
        180.0,
        0.0,
    );
    let player_vid = server
        .dim_world()
        .resource::<ProvingGroundState>()
        .player_vehicle_id
        .unwrap();
    let tank_pos = {
        let world = server.dim_world();
        world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == player_vid)
            .unwrap()
            .chassis
            .pos
    };

    server.send_sector0(
        gunner,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: player_vid,
            seat_id: "rcws_mg".into(),
        }),
    );
    server.ticks_all(2);

    // 1) Aim sharply downward straight forward over the GPS doghouse & turret roof while holding fire.
    let aim_down_into_roof = [
        (tank_pos.x + 0.6) as f32,
        (tank_pos.y + 0.2) as f32,
        (tank_pos.z - 5.5) as f32,
    ];
    let ammo_before = {
        let world = server.dim_world();
        let v = world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == player_vid)
            .unwrap();
        v.mg_mag_ammo.get(2).copied().unwrap_or(0)
    };
    let mut self_blocked_spawns = 0usize;
    for seq in 1..=15_u32 {
        server.send_sector0(
            gunner,
            &ClientMessage::VehicleInput(VehicleInputMsg {
                vehicle_id: player_vid,
                seq,
                throttle: 0.0,
                steer: 0.0,
                brake: true,
                aim_world: aim_down_into_roof,
                fire_primary: true,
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
                commander_aim_world: aim_down_into_roof,
            }),
        );
        let pkts = server.ticks_all(1);
        for msg in decode_sector0_packets(&pkts) {
            if matches!(msg, ServerMessage::ProjectileSpawn(p) if p.owner_vehicle_id == player_vid)
            {
                self_blocked_spawns += 1;
            }
        }
    }

    let (rcws_pitch_deg, ammo_after_down) = {
        let world = server.dim_world();
        let v = world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == player_vid)
            .unwrap();
        (
            v.turret.rcws_pitch_rad.to_degrees(),
            v.mg_mag_ammo.get(2).copied().unwrap_or(0),
        )
    };
    assert!(
        rcws_pitch_deg > -6.0,
        "RCWS aiming down over forward GPS doghouse must elevate clear of roof (not clip at -15 deg), got {rcws_pitch_deg:.2} deg"
    );
    assert_eq!(
        self_blocked_spawns, 0,
        "RCWS aimed downward into own turret roof/doghouse must inhibit firing (not shoot through own tank)"
    );
    assert_eq!(
        ammo_after_down, ammo_before,
        "inhibited RCWS self-fire must not consume belt ammo"
    );

    // 2) Explicitly force rcws_pitch_rad = -14 deg into the GPS doghouse & verify fire is strictly inhibited!
    {
        let world = server.dim_world();
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == player_vid {
                v.turret.rcws_yaw_rad = 0.0;
                v.turret.rcws_pitch_rad = -14.0_f32.to_radians();
                v.weapon_cooldowns_s.fill(0.0);
            }
        }
    }
    // Check that aiming level forward fires cleanly once clear!
    let aim_level_forward = [
        (tank_pos.x + 0.6) as f32,
        (tank_pos.y + 3.0) as f32,
        (tank_pos.z - 60.0) as f32,
    ];
    let mut level_spawns = 0usize;
    for seq in 20..=26_u32 {
        server.send_sector0(
            gunner,
            &ClientMessage::VehicleInput(VehicleInputMsg {
                vehicle_id: player_vid,
                seq,
                throttle: 0.0,
                steer: 0.0,
                brake: true,
                aim_world: aim_level_forward,
                fire_primary: true,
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
                commander_aim_world: aim_level_forward,
            }),
        );
        let pkts = server.ticks_all(1);
        for msg in decode_sector0_packets(&pkts) {
            if matches!(msg, ServerMessage::ProjectileSpawn(p) if p.owner_vehicle_id == player_vid)
            {
                level_spawns += 1;
            }
        }
    }
    assert!(
        level_spawns > 0,
        "RCWS aiming level forward above the GPS doghouse must fire normally"
    );
}

#[test]
fn e2e_deco_breakage_barrel_vs_tank_crater_under_tank_no_dead_xray_and_ramming() {
    let mut server = TestServer::start();
    let (_shooter_anchor, shooter_session) = server.join_player_facing(
        DRIVER_UUID,
        "PlaytestTester",
        DVec3::new(0.0, f64::from(GROUND_SURFACE_Y), 18.0),
        180.0,
        0.0,
    );
    server.ticks_all(2);

    // Spawn two fresh Abrams tanks: Tank A (player) and Tank B (target 12 m ahead facing away so bustle rack faces us).
    let (vid_a, vid_b, pos_b) = {
        let world = server.dim_world();
        let cat = world.resource::<VehicleCatalog>().clone();
        let spec = cat.get("m1a2_sepv3_abrams").unwrap().clone();
        let mut ids = world.resource_mut::<sector0_server::vehicle_plugin::NextIds>();
        let id_a = ids.alloc_vehicle();
        let id_b = ids.alloc_vehicle();
        let p_a = glam::DVec3::new(12.0, GROUND_SURFACE_Y as f64, 12.0);
        let p_b = glam::DVec3::new(12.0, GROUND_SURFACE_Y as f64, -2.0);
        let ea = world.spawn(Vehicle::new(id_a, &spec, p_a, 0.0)).id();
        let eb = world.spawn(Vehicle::new(id_b, &spec, p_b, 0.0)).id();
        let mut idx = world.resource_mut::<sector0_server::vehicle_plugin::VehicleIndex>();
        idx.0.insert(id_a, ea);
        idx.0.insert(id_b, eb);
        (id_a, id_b, p_b)
    };
    server.ticks_all(3);

    // 1) Fire M908 HE straight into Tank B's rear bustle rack -> breaks local deco bits AND
    //    naturally excavates ground blocks directly underneath Tank B (no artificial footprint shield).
    let m908_he = {
        let world = server.dim_world();
        world
            .resource::<VehicleCatalog>()
            .get("m1a2_sepv3_abrams")
            .unwrap()
            .find_shell("m908_he")
            .unwrap()
            .clone()
    };
    {
        let world = server.dim_world();
        world.write_message(SpawnProjectileRequest {
            owner_vehicle_id: vid_a,
            shooter_player: Some(shooter_session),
            shell: m908_he.clone(),
            origin: pos_b + glam::DVec3::new(0.0, 2.15, 6.0),
            dir: glam::DVec3::new(0.0, 0.0, -1.0),
            seed: 9101,
        });
    }
    server.ticks_all(4);

    let deco_mask = {
        let world = server.dim_world();
        world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == vid_b)
            .unwrap()
            .destroyed_deco_mask
    };
    assert!(
        deco_mask != 0 && deco_mask.count_ones() < 40,
        "HE hit on rear bustle rack must break only struck/nearby deco elements, mask=0x{deco_mask:X} (bits={})",
        deco_mask.count_ones()
    );
    assert_eq!(
        server.block_at(
            pos_b.x.floor() as i32,
            GROUND_SURFACE_Y - 1,
            pos_b.z.floor() as i32
        ),
        BlockStateId::AIR,
        "HE impact on target tank must naturally excavate ground blocks directly underneath the struck tank"
    );

    // 2) Mark Tank B knocked out and shoot it again -> must emit ZERO XRayHit packets!
    {
        let world = server.dim_world();
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == vid_b {
                v.damage.knocked_out = true;
            }
        }
        world.write_message(SpawnProjectileRequest {
            owner_vehicle_id: vid_a,
            shooter_player: Some(shooter_session),
            shell: m908_he,
            origin: pos_b + glam::DVec3::new(0.0, 1.15, 6.0),
            dir: glam::DVec3::new(0.0, 0.0, -1.0),
            seed: 9102,
        });
    }
    let dead_pkts = server.ticks_all(3);
    let dead_msgs = decode_sector0_packets(&dead_pkts);
    assert!(
        !dead_msgs
            .iter()
            .any(|m| matches!(m, ServerMessage::XRayHit(_))),
        "shooting an already knocked-out tank must NOT pop up XRayHit"
    );

    // 3) Barrel vs other tank: place Tank A next to Tank B (4.6 m apart), seat player in Tank A, and sweep barrel into Tank B!
    {
        let world = server.dim_world();
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == vid_a {
                v.chassis.pos = glam::DVec3::new(16.6, GROUND_SURFACE_Y as f64, -2.0);
                v.chassis.vel = glam::DVec3::ZERO;
                v.turret.yaw_rad = 0.0;
                v.turret.pitch_rad = 0.0;
            }
            if v.id == vid_b {
                v.damage.knocked_out = false;
                v.chassis.pos = glam::DVec3::new(12.0, GROUND_SURFACE_Y as f64, -2.0);
                v.chassis.vel = glam::DVec3::ZERO;
            }
        }
    }
    let (_driver_anchor, driver_session) = server.join_player_facing(
        Uuid::from_u128(0xD00D_F00D),
        "PlaytestDriver",
        DVec3::new(16.6, f64::from(GROUND_SURFACE_Y), 2.5),
        180.0,
        0.0,
    );
    server.send_sector0(
        driver_session,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: vid_a,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(2);
    {
        let world = server.dim_world();
        let va = world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == vid_a)
            .unwrap();
        assert!(
            va.seats.contains_key("driver_main"),
            "PlaytestDriver must be seated in Tank A driver_main before barrel sweep test"
        );
    }
    let mut tank_contact_yaws: Vec<f32> = Vec::new();
    for seq in 1..=50_u32 {
        server.send_sector0(
            driver_session,
            &ClientMessage::VehicleInput(VehicleInputMsg {
                vehicle_id: vid_a,
                seq,
                throttle: 0.0,
                steer: 0.0,
                brake: true,
                aim_world: [12.0, (GROUND_SURFACE_Y as f32) + 1.8, -2.0],
                fire_primary: false,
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
                commander_aim_world: [12.0, (GROUND_SURFACE_Y as f32) + 1.8, -2.0],
            }),
        );
        server.ticks_all(1);
        let world = server.dim_world();
        let va = world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == vid_a)
            .unwrap();
        tank_contact_yaws.push(va.turret.yaw_rad);
    }
    let (yaw_blocked_deg, barrel_blocked) = {
        let world = server.dim_world();
        let va = world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == vid_a)
            .unwrap();
        (va.turret.yaw_rad.to_degrees(), va.barrel_wall_blocked)
    };
    assert!(
        barrel_blocked && yaw_blocked_deg > 10.0 && yaw_blocked_deg < 80.0,
        "barrel sweeping into adjacent Abrams must physically stop against its hull/turret, yaw={yaw_blocked_deg:.1}, blocked={barrel_blocked}"
    );
    // After the 40 deg/s turret finishes sweeping ~52 deg to contact (~27 ticks), yaw must stay locked without jitter.
    let tail_yaws = &tank_contact_yaws[32..];
    let min_tank_yaw = tail_yaws.iter().copied().fold(f32::INFINITY, f32::min);
    let max_tank_yaw = tail_yaws.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    assert!(
        (max_tank_yaw - min_tank_yaw) < 0.008,
        "barrel held pressed against another tank must NOT jitter: min={min_tank_yaw:.4}, max={max_tank_yaw:.4}"
    );

    // 3b) Driving forward with barrel depressed down into ground must NOT jerk turret yaw left/right!
    {
        let world = server.dim_world();
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == vid_a {
                v.chassis.pos = glam::DVec3::new(28.0, GROUND_SURFACE_Y as f64, 10.0);
                v.chassis.vel = glam::DVec3::new(0.0, 0.0, -8.0);
                v.chassis.pitch_rad = -0.08;
                v.turret.yaw_rad = 0.0;
                v.turret.pitch_rad = -0.17;
            }
        }
    }
    let mut max_depressed_drive_yaw = 0.0_f32;
    for seq in 55..=80_u32 {
        let aim_down = {
            let world = server.dim_world();
            let va = world
                .query::<&Vehicle>()
                .iter(world)
                .find(|v| v.id == vid_a)
                .unwrap();
            [
                va.chassis.pos.x as f32,
                (GROUND_SURFACE_Y as f32) - 4.0,
                (va.chassis.pos.z - 12.0) as f32,
            ]
        };
        server.send_sector0(
            driver_session,
            &ClientMessage::VehicleInput(VehicleInputMsg {
                vehicle_id: vid_a,
                seq,
                throttle: 1.0,
                steer: 0.0,
                brake: false,
                aim_world: aim_down,
                fire_primary: false,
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
                commander_aim_world: aim_down,
            }),
        );
        server.ticks_all(1);
        let world = server.dim_world();
        let va = world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == vid_a)
            .unwrap();
        max_depressed_drive_yaw = max_depressed_drive_yaw.max(va.turret.yaw_rad.abs());
    }
    assert!(
        max_depressed_drive_yaw < 0.015,
        "driving forward with barrel lowered must lift pitch smoothly without jerking turret yaw (max |yaw|={max_depressed_drive_yaw:.4} rad)"
    );

    // 4) High-speed War Thunder ram: drive Tank A nose-first at 12 m/s into parked Tank B -> shoves Tank B smoothly & damages tracks!
    let b_z_before = pos_b.z;
    let b_track_hp_before = {
        let world = server.dim_world();
        let mut hp = 0.0_f32;
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == vid_a {
                v.chassis.pos = glam::DVec3::new(12.0, GROUND_SURFACE_Y as f64, 6.2);
                v.chassis.vel = glam::DVec3::new(0.0, 0.0, -12.0);
                v.turret.yaw_rad = 0.0;
                if let Some(ctrl) = v.driver_control.as_mut() {
                    ctrl.throttle = 1.0;
                    ctrl.brake = false;
                }
            }
            if v.id == vid_b {
                v.chassis.pos = glam::DVec3::new(12.0, GROUND_SURFACE_Y as f64, -2.0);
                v.chassis.vel = glam::DVec3::ZERO;
                hp = v
                    .damage
                    .modules
                    .iter()
                    .filter(|m| m.id == "left_track" || m.id == "right_track")
                    .map(|m| m.hp)
                    .sum();
            }
        }
        hp
    };
    for seq in 85..=97_u32 {
        server.send_sector0(
            driver_session,
            &ClientMessage::VehicleInput(VehicleInputMsg {
                vehicle_id: vid_a,
                seq,
                throttle: 1.0,
                steer: 0.0,
                brake: false,
                aim_world: [12.0, (GROUND_SURFACE_Y as f32) + 1.8, -50.0],
                fire_primary: false,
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
                commander_aim_world: [12.0, (GROUND_SURFACE_Y as f32) + 1.8, -50.0],
            }),
        );
        server.ticks_all(1);
    }
    let (b_z_after, b_track_hp_after) = {
        let world = server.dim_world();
        let vb = world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == vid_b)
            .unwrap();
        let hp: f32 = vb
            .damage
            .modules
            .iter()
            .filter(|m| m.id == "left_track" || m.id == "right_track")
            .map(|m| m.hp)
            .sum();
        (vb.chassis.pos.z, hp)
    };
    assert!(
        b_z_after < b_z_before - 0.5,
        "high-speed ram must physically shove parked Tank B along -Z (before={b_z_before:.2}, after={b_z_after:.2})"
    );
    assert!(
        b_track_hp_after < b_track_hp_before,
        "high-speed ram must inflict kinetic track damage (before={b_track_hp_before:.1}, after={b_track_hp_after:.1})"
    );
}

#[test]
fn driving_with_depressed_barrel_over_bump_has_zero_pitch_sawtooth_and_zero_yaw_stutter() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_anchor, driver_session) = server.join_player_facing(
        DRIVER_UUID,
        "BumpDriver",
        DVec3::new(0.0, ground_y, 12.0),
        180.0,
        0.0,
    );
    let player_vid = server
        .dim_world()
        .resource::<ProvingGroundState>()
        .player_vehicle_id
        .unwrap();

    server.send_sector0(
        driver_session,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: player_vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(2);

    let stone_id = server
        .blocks_resource()
        .default_state("minecraft:stone")
        .unwrap();

    // Place three solid voxel test features in clear open proving-ground lanes:
    // 1) A continuous 2-block-high stone shelf at x in [4..=8], y in [GROUND_SURFACE_Y..=+1], z in [-24..=12]
    //    (top y = GROUND_SURFACE_Y + 2, right at depressed Abrams barrel height while hull drives cleanly along x = 0).
    // 2) A narrow 2-block-high stone berm at x = -16 (x in [-16.0, -15.0]), y in [GROUND_SURFACE_Y..=+1],
    //    z = -4 (z in [-4.0, -3.0]) for testing nose-down driving where +0.24 rad lift reduces hits
    //    without reaching 0 yet while +-0.18 rad yaw WOULD clear the narrow post.
    // 3) A narrow 1-block ground bump at x = -6, y = GROUND_SURFACE_Y, z = -4 directly under a
    //    3-block-high overhead ceiling at y = GROUND_SURFACE_Y + 3 (x in [-7..=-5], z in [-5..=-3]),
    //    where `max_p_lim` (+20 deg) hits the ceiling while `lift_cap` clears into the gap.
    {
        let world = server.dim_world();
        let dim = world
            .query_filtered::<Entity, With<WorldDim>>()
            .single(world)
            .unwrap();
        for x in 4..=8 {
            for z in -24..=12 {
                for dy in 0..=1 {
                    world.write_message(
                        mcrs_minecraft_engine_world::block_update::BlockSetRequest {
                            dimension: dim,
                            pos: BlockPos::new(x, GROUND_SURFACE_Y + dy, z),
                            new_state: stone_id,
                            flags: mcrs_minecraft_simulation::BlockUpdateFlags::CLIENTS,
                            recursion_left: 0,
                        },
                    );
                }
            }
        }
        for dy in 0..=1 {
            world.write_message(mcrs_minecraft_engine_world::block_update::BlockSetRequest {
                dimension: dim,
                pos: BlockPos::new(-16, GROUND_SURFACE_Y + dy, -4),
                new_state: stone_id,
                flags: mcrs_minecraft_simulation::BlockUpdateFlags::CLIENTS,
                recursion_left: 0,
            });
        }
        world.write_message(mcrs_minecraft_engine_world::block_update::BlockSetRequest {
            dimension: dim,
            pos: BlockPos::new(-6, GROUND_SURFACE_Y, -4),
            new_state: stone_id,
            flags: mcrs_minecraft_simulation::BlockUpdateFlags::CLIENTS,
            recursion_left: 0,
        });
        for x in -7..=-5 {
            for z in -5..=-3 {
                world.write_message(mcrs_minecraft_engine_world::block_update::BlockSetRequest {
                    dimension: dim,
                    pos: BlockPos::new(x, GROUND_SURFACE_Y + 3, z),
                    new_state: stone_id,
                    flags: mcrs_minecraft_simulation::BlockUpdateFlags::CLIENTS,
                    recursion_left: 0,
                });
            }
        }
    }
    server.ticks_all(2);

    // Scenario A1 (Bug B): Steady forward driving along flat ground with barrel depressed onto
    // the solid y=66 stone shelf plus realistic subtle chassis suspension ripple (+-0.0012 rad).
    // Clearance margin + hysteresis must absorb the ripple with ZERO pitch sawtooth reversals!
    {
        let world = server.dim_world();
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == player_vid {
                v.chassis.pos = glam::DVec3::new(0.0, ground_y, 8.0);
                v.chassis.vel = glam::DVec3::new(0.0, 0.0, -5.0);
                v.chassis.yaw_rad = 0.0;
                v.chassis.pitch_rad = 0.0;
                v.chassis.roll_rad = 0.0;
                v.turret.yaw_rad = -FRAC_PI_2; // pointing +X across the shelf
                v.turret.pitch_rad = -0.02; // starts grazing shelf so initial lift engages
                v.turret.prev_chassis_rot = None;
            }
        }
    }

    let far_right_down_aim = [2000.0_f32, (ground_y as f32) - 350.0, 0.0_f32];
    let desired_world_yaw = (-far_right_down_aim[0]).atan2(-far_right_down_aim[2]);
    let mut steady_pitch_samples: Vec<f32> = Vec::new();
    let mut blocked_ticks = 0usize;

    for seq in 1..=26_u32 {
        // Subtle suspension roll ripple (+-0.0012 rad) simulating rough ground driving.
        if seq >= 5 {
            let ripple = if seq % 2 == 0 { -0.0012 } else { 0.0012 };
            let world = server.dim_world();
            for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
                if v.id == player_vid {
                    v.chassis.roll_rad = ripple;
                }
            }
        }
        server.send_sector0(
            driver_session,
            &ClientMessage::VehicleInput(VehicleInputMsg {
                vehicle_id: player_vid,
                seq,
                throttle: 0.7,
                steer: 0.0,
                brake: false,
                aim_world: far_right_down_aim,
                fire_primary: false,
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
                commander_aim_world: far_right_down_aim,
            }),
        );
        server.ticks_all(1);
        let world = server.dim_world();
        let va = world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == player_vid)
            .unwrap();
        if va.barrel_wall_blocked {
            blocked_ticks += 1;
        }
        if seq >= 6 {
            steady_pitch_samples.push(va.turret.pitch_rad);
        }
    }

    assert!(
        blocked_ticks >= 15,
        "test must actively engage barrel-vs-voxel collision over the stone shelf, blocked_ticks={blocked_ticks}"
    );

    let mut pitch_reversals = 0usize;
    let mut prev_nonzero_sign = 0.0_f32;
    for pair in steady_pitch_samples.windows(2) {
        let dp = pair[1] - pair[0];
        if dp.abs() > 0.001 {
            let s = dp.signum();
            if prev_nonzero_sign != 0.0 && s != prev_nonzero_sign {
                pitch_reversals += 1;
            }
            prev_nonzero_sign = s;
        }
    }
    let min_p = steady_pitch_samples
        .iter()
        .copied()
        .fold(f32::INFINITY, f32::min);
    let max_p = steady_pitch_samples
        .iter()
        .copied()
        .fold(f32::NEG_INFINITY, f32::max);
    assert_eq!(
        pitch_reversals, 0,
        "depressed barrel riding over solid bump must have ZERO pitch sawtooth reversals, got {pitch_reversals}; samples={steady_pitch_samples:?}"
    );
    assert!(
        (max_p - min_p) < 0.004,
        "depressed barrel resting on solid bump must hold steady pitch (<0.004 rad span), span={:.4} rad; samples={steady_pitch_samples:?}",
        max_p - min_p
    );

    // Scenario A2 (Bug A): Drive + steer (`steer = 0.45`) with deeper chassis roll dips (-0.008 rad)
    // that actively re-bury the barrel into the stone shelf (`old_hits > 0`) during turns.
    // Pre-lift before Phase 1 must keep stabilized world yaw locked without single-tick freeze/stutter!
    {
        let world = server.dim_world();
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == player_vid {
                v.chassis.pos = glam::DVec3::new(0.0, ground_y, 6.0);
                v.chassis.vel = glam::DVec3::new(0.0, 0.0, -5.0);
                v.chassis.yaw_rad = 0.0;
                v.chassis.pitch_rad = 0.0;
                v.chassis.roll_rad = 0.0;
                v.turret.yaw_rad = -FRAC_PI_2;
                v.turret.pitch_rad = 0.02;
                v.turret.prev_chassis_rot = None;
                v.barrel_wall_blocked = false;
                v.barrel_clear_time_s = 0.0;
            }
        }
    }
    let mut world_yaw_errors: Vec<f32> = Vec::new();
    let mut a2_blocked_ticks = 0usize;
    for seq in 30..=55_u32 {
        if seq >= 34 && seq % 4 == 0 {
            let world = server.dim_world();
            for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
                if v.id == player_vid {
                    v.chassis.roll_rad -= 0.008;
                }
            }
        }
        server.send_sector0(
            driver_session,
            &ClientMessage::VehicleInput(VehicleInputMsg {
                vehicle_id: player_vid,
                seq,
                throttle: 0.7,
                steer: 0.45,
                brake: false,
                aim_world: far_right_down_aim,
                fire_primary: false,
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
                commander_aim_world: far_right_down_aim,
            }),
        );
        server.ticks_all(1);
        let world = server.dim_world();
        let va = world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == player_vid)
            .unwrap();
        if va.barrel_wall_blocked {
            a2_blocked_ticks += 1;
        }
        if seq >= 34 {
            let mut world_yaw = (va.chassis.yaw_rad + va.turret.yaw_rad) - desired_world_yaw;
            while world_yaw > std::f32::consts::PI {
                world_yaw -= 2.0 * std::f32::consts::PI;
            }
            while world_yaw < -std::f32::consts::PI {
                world_yaw += 2.0 * std::f32::consts::PI;
            }
            world_yaw_errors.push(world_yaw.abs());
        }
    }
    assert!(
        a2_blocked_ticks >= 5,
        "Scenario A2 must actively engage barrel-vs-voxel collision during turns, a2_blocked_ticks={a2_blocked_ticks}"
    );
    let max_world_yaw_err = world_yaw_errors.iter().copied().fold(0.0_f32, f32::max);
    assert!(
        max_world_yaw_err < 0.012,
        "stabilized yaw must NOT freeze/stutter when chassis dips barrel into terrain bump, max_world_yaw_err={max_world_yaw_err:.4} rad; errors={world_yaw_errors:?}"
    );

    // Scenario B (Bug C): Driving nose-down directly toward a narrow 2-block berm (x = -16, z = -4)
    // where +0.24 rad lift reduces hits without reaching 0 on tick 1 (and +-0.18 rad yaw clears sides)
    // -> must pitch up smoothly with ZERO lateral yaw kick!
    {
        let world = server.dim_world();
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == player_vid {
                v.chassis.pos = glam::DVec3::new(-15.5, ground_y, 2.0);
                v.chassis.vel = glam::DVec3::new(0.0, 0.0, -1.5);
                v.chassis.angular_vel = glam::Vec3::ZERO;
                v.chassis.yaw_rad = 0.0;
                v.chassis.pitch_rad = -0.10;
                v.chassis.roll_rad = 0.0;
                v.turret.yaw_rad = 0.0;
                v.turret.pitch_rad = -0.17;
                v.turret.prev_chassis_rot = None;
            }
        }
    }
    let straight_down_aim = [-15.5_f32, (ground_y as f32) - 400.0, -2000.0_f32];
    let mut max_berm_yaw = 0.0_f32;
    let mut max_berm_world_yaw = 0.0_f32;
    let mut berm_pitches = Vec::new();
    let mut berm_yaws = Vec::new();
    for seq in 60..=68_u32 {
        server.send_sector0(
            driver_session,
            &ClientMessage::VehicleInput(VehicleInputMsg {
                vehicle_id: player_vid,
                seq,
                throttle: 0.25,
                steer: 0.0,
                brake: false,
                aim_world: straight_down_aim,
                fire_primary: false,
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
                commander_aim_world: straight_down_aim,
            }),
        );
        server.ticks_all(1);
        let world = server.dim_world();
        let va = world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == player_vid)
            .unwrap();
        max_berm_yaw = max_berm_yaw.max(va.turret.yaw_rad.abs());
        max_berm_world_yaw = max_berm_world_yaw.max((va.chassis.yaw_rad + va.turret.yaw_rad).abs());
        berm_pitches.push(va.turret.pitch_rad);
        berm_yaws.push((va.chassis.yaw_rad, va.turret.yaw_rad));
    }
    assert!(
        max_berm_yaw < 0.015 && max_berm_world_yaw < 0.015,
        "driving nose-down into a berm must lift pitch instead of kicking turret yaw sideways, max |turret_yaw|={max_berm_yaw:.4}, max |world_yaw|={max_berm_world_yaw:.4}, yaws={berm_yaws:?}, pitches={berm_pitches:?}"
    );
    assert!(
        *berm_pitches.last().unwrap() > 0.0,
        "barrel driving into 2-block berm must elevate cleanly upward, pitches={berm_pitches:?}"
    );

    // Scenario C: 1-block ground bump (`y = GROUND_SURFACE_Y`) directly underneath a 3-block
    // overhead ceiling (`y = GROUND_SURFACE_Y + 3`, where `max_p_lim = +20 deg` hits the ceiling).
    // Depressed barrel must lift smoothly into the clear gap via `lift_cap` without hitting the
    // ceiling or triggering a lateral yaw kick.
    {
        let world = server.dim_world();
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == player_vid {
                v.chassis.pos = glam::DVec3::new(-5.5, ground_y, 2.0);
                v.chassis.vel = glam::DVec3::new(0.0, 0.0, -1.5);
                v.chassis.angular_vel = glam::Vec3::ZERO;
                v.chassis.yaw_rad = 0.0;
                v.chassis.pitch_rad = -0.08;
                v.chassis.roll_rad = 0.0;
                v.turret.yaw_rad = 0.0;
                v.turret.pitch_rad = -0.17;
                v.turret.prev_chassis_rot = None;
                v.barrel_wall_blocked = false;
                v.barrel_clear_time_s = 0.0;
            }
        }
    }
    let ceiling_down_aim = [-5.5_f32, (ground_y as f32) - 400.0, -2000.0_f32];
    let mut c_blocked_ticks = 0usize;
    let mut max_c_yaw = 0.0_f32;
    let mut max_c_world_yaw = 0.0_f32;
    let mut c_pitches = Vec::new();
    for seq in 70..=78_u32 {
        server.send_sector0(
            driver_session,
            &ClientMessage::VehicleInput(VehicleInputMsg {
                vehicle_id: player_vid,
                seq,
                throttle: 0.25,
                steer: 0.0,
                brake: false,
                aim_world: ceiling_down_aim,
                fire_primary: false,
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
                commander_aim_world: ceiling_down_aim,
            }),
        );
        server.ticks_all(1);
        let world = server.dim_world();
        let va = world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == player_vid)
            .unwrap();
        if va.barrel_wall_blocked {
            c_blocked_ticks += 1;
        }
        max_c_yaw = max_c_yaw.max(va.turret.yaw_rad.abs());
        max_c_world_yaw = max_c_world_yaw.max((va.chassis.yaw_rad + va.turret.yaw_rad).abs());
        c_pitches.push(va.turret.pitch_rad);
    }
    let max_c_pitch = c_pitches.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    assert!(
        c_blocked_ticks >= 1,
        "Scenario C must actively engage the 1-block ground bump under the ceiling, c_blocked_ticks={c_blocked_ticks}, pitches={c_pitches:?}"
    );
    assert!(
        max_c_yaw < 0.015 && max_c_world_yaw < 0.015,
        "ground bump under 3-block ceiling must lift into clear gap with zero yaw kick, max |turret_yaw|={max_c_yaw:.4}, max |world_yaw|={max_c_world_yaw:.4}, pitches={c_pitches:?}"
    );
    assert!(
        max_c_pitch > -0.15 && max_c_pitch < 0.20,
        "barrel must lift smoothly into clear gap below ceiling without driving to max elevation, max_c_pitch={max_c_pitch:.4}, pitches={c_pitches:?}"
    );
    // Confirm the ceiling at y = GROUND_SURFACE_Y + 3 actually blocks max_p_lim (+20 deg).
    {
        let world = server.dim_world();
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == player_vid {
                v.chassis.pos = glam::DVec3::new(-5.5, ground_y, 2.0);
                v.chassis.vel = glam::DVec3::ZERO;
                v.chassis.pitch_rad = -0.08;
                v.turret.yaw_rad = 0.0;
                v.turret.pitch_rad = 0.15;
                v.turret.prev_chassis_rot = None;
                v.barrel_wall_blocked = false;
                v.barrel_clear_time_s = 0.0;
            }
        }
    }
    let ceiling_up_aim = [-5.5_f32, (ground_y as f32) + 800.0, -2000.0_f32];
    let mut ceiling_blocked = false;
    for seq in 80..=92_u32 {
        server.send_sector0(
            driver_session,
            &ClientMessage::VehicleInput(VehicleInputMsg {
                vehicle_id: player_vid,
                seq,
                throttle: 0.0,
                steer: 0.0,
                brake: true,
                aim_world: ceiling_up_aim,
                fire_primary: false,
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
                commander_aim_world: ceiling_up_aim,
            }),
        );
        server.ticks_all(1);
        let world = server.dim_world();
        let va = world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == player_vid)
            .unwrap();
        if va.barrel_wall_blocked {
            ceiling_blocked = true;
            assert!(
                va.turret.pitch_rad < 19.5_f32.to_radians(),
                "overhead ceiling at y = GROUND_SURFACE_Y + 3 must arrest barrel below +20 deg, got {:.4} rad",
                va.turret.pitch_rad
            );
            break;
        }
    }
    assert!(
        ceiling_blocked,
        "Scenario C setup check failed: overhead ceiling at y = GROUND_SURFACE_Y + 3 must block max_p_lim (+20 deg)"
    );
}

#[test]
fn barrel_blocked_by_tall_building_wall_does_not_teleport_upward() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_anchor, driver_session) = server.join_player_facing(
        DRIVER_UUID,
        "TallWallDriver",
        DVec3::new(0.0, ground_y, 12.0),
        180.0,
        0.0,
    );
    let player_vid = server
        .dim_world()
        .resource::<ProvingGroundState>()
        .player_vehicle_id
        .unwrap();

    server.send_sector0(
        driver_session,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: player_vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(2);

    // Build a solid 4-block-tall building wall at x = 4 (x in [4, 5], y in [GROUND_SURFACE_Y..=+3], z in [-18..=12]).
    let stone_id = server
        .blocks_resource()
        .default_state("minecraft:stone")
        .unwrap();
    {
        let world = server.dim_world();
        let dim = world
            .query_filtered::<Entity, With<WorldDim>>()
            .single(world)
            .unwrap();
        for z in -18..=12 {
            for dy in 0..=3 {
                world.write_message(mcrs_minecraft_engine_world::block_update::BlockSetRequest {
                    dimension: dim,
                    pos: BlockPos::new(4, GROUND_SURFACE_Y + dy, z),
                    new_state: stone_id,
                    flags: mcrs_minecraft_simulation::BlockUpdateFlags::CLIENTS,
                    recursion_left: 0,
                });
            }
        }
    }
    server.ticks_all(2);

    // Part 1: Stationary tank parallel to the 4-block building wall sweeps turret right (+X)
    // straight into the facade — must arrest horizontally, emit BarrelBlockThud, and stay level
    // with ZERO upward pitch teleport.
    {
        let world = server.dim_world();
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == player_vid {
                v.chassis.pos = glam::DVec3::new(0.0, ground_y, 4.0);
                v.chassis.vel = glam::DVec3::ZERO;
                v.chassis.angular_vel = glam::Vec3::ZERO;
                v.chassis.yaw_rad = 0.0;
                v.chassis.pitch_rad = 0.0;
                v.chassis.roll_rad = 0.0;
                v.turret.yaw_rad = 0.0;
                v.turret.pitch_rad = 0.0;
                v.turret.prev_chassis_rot = None;
                v.barrel_wall_blocked = false;
                v.barrel_clear_time_s = 0.0;
                v.barrel_thud_cooldown_s = 0.0;
            }
        }
    }

    let aim_into_wall = [25.0_f32, (ground_y + 2.05) as f32, 4.0_f32];
    let mut blocked_ticks = 0usize;
    let mut thud_count = 0usize;
    let mut max_pitch = f32::NEG_INFINITY;
    let mut min_pitch = f32::INFINITY;
    let mut final_yaw = 0.0_f32;

    for seq in 1..=45_u32 {
        server.send_sector0(
            driver_session,
            &ClientMessage::VehicleInput(VehicleInputMsg {
                vehicle_id: player_vid,
                seq,
                throttle: 0.0,
                steer: 0.0,
                brake: true,
                aim_world: aim_into_wall,
                fire_primary: false,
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
                commander_aim_world: aim_into_wall,
            }),
        );
        let pkts = server.ticks_all(1);
        for msg in decode_sector0_packets(&pkts) {
            if let ServerMessage::VehicleCue(c) = msg
                && c.vehicle_id == player_vid
                && c.kind == sector0_protocol::messages::VehicleCueKind::BarrelBlockThud
            {
                thud_count += 1;
            }
        }
        let world = server.dim_world();
        let va = world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == player_vid)
            .unwrap();
        if va.barrel_wall_blocked {
            blocked_ticks += 1;
        }
        max_pitch = max_pitch.max(va.turret.pitch_rad);
        min_pitch = min_pitch.min(va.turret.pitch_rad);
        final_yaw = va.turret.yaw_rad;
    }

    assert!(
        blocked_ticks >= 10,
        "barrel turning into 4-block building wall must engage collision, blocked_ticks={blocked_ticks}"
    );
    assert!(
        thud_count >= 1,
        "barrel contacting 4-block building wall must emit BarrelBlockThud, got {thud_count}"
    );
    assert!(
        final_yaw < -0.25 && final_yaw > -1.05,
        "barrel must arrest horizontally against 4-block wall before clipping, final_yaw={final_yaw:.4}"
    );
    assert!(
        max_pitch < 0.02 && min_pitch > -0.02,
        "barrel blocked by 4-block building wall must stay level with ZERO upward teleport, pitch range=[{min_pitch:.4}, {max_pitch:.4}]"
    );

    // Part 2: Moving tank driving along the 4-block building wall with barrel angled into the
    // facade — must slide horizontally along the wall azimuth with ZERO upward pitch teleport.
    {
        let world = server.dim_world();
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == player_vid {
                v.chassis.pos = glam::DVec3::new(0.5, ground_y, 6.0);
                v.chassis.vel = glam::DVec3::new(0.0, 0.0, -4.0);
                v.chassis.angular_vel = glam::Vec3::ZERO;
                v.chassis.yaw_rad = 0.0;
                v.chassis.pitch_rad = 0.0;
                v.chassis.roll_rad = 0.0;
                v.turret.yaw_rad = -0.80;
                v.turret.pitch_rad = 0.0;
                v.turret.prev_chassis_rot = None;
                v.barrel_wall_blocked = false;
                v.barrel_clear_time_s = 0.0;
                v.barrel_thud_cooldown_s = 0.0;
            }
        }
    }

    let aim_through_facade = [25.0_f32, (ground_y + 2.05) as f32, 0.0_f32];
    let mut move_max_pitch = f32::NEG_INFINITY;
    let mut move_min_pitch = f32::INFINITY;
    let mut move_end_yaw = -0.80_f32;
    let mut move_pitches = Vec::new();
    let mut move_yaws = Vec::new();

    for seq in 50..=69_u32 {
        server.send_sector0(
            driver_session,
            &ClientMessage::VehicleInput(VehicleInputMsg {
                vehicle_id: player_vid,
                seq,
                throttle: 0.5,
                steer: 0.0,
                brake: false,
                aim_world: aim_through_facade,
                fire_primary: false,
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
                commander_aim_world: aim_through_facade,
            }),
        );
        server.ticks_all(1);
        let world = server.dim_world();
        let va = world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == player_vid)
            .unwrap();
        move_max_pitch = move_max_pitch.max(va.turret.pitch_rad);
        move_min_pitch = move_min_pitch.min(va.turret.pitch_rad);
        move_end_yaw = va.turret.yaw_rad;
        move_pitches.push(va.turret.pitch_rad);
        move_yaws.push(va.turret.yaw_rad);
    }

    assert!(
        move_max_pitch < 0.05 && move_min_pitch > -0.05,
        "moving tank barrel pressed against 4-block building wall must have ZERO upward pitch teleport, range=[{move_min_pitch:.4}, {move_max_pitch:.4}], pitches={move_pitches:?}"
    );
    assert!(
        move_end_yaw > -0.72,
        "moving tank barrel pressed into 4-block building wall must slide horizontally along facade, move_end_yaw={move_end_yaw:.4}, yaws={move_yaws:?}"
    );
}

#[test]
fn multi_tank_roster_catalog_spawn_neutral_steer_ess_hunter_killer_and_t55am_controls() {
    use sector0_data::vehicle::WeaponRole;
    use sector0_protocol::messages::{FLAG_ESS_ACTIVE, FLAG_HUNTER_KILLER, FLAG_IR_SPOTLIGHT};

    // 1) VehicleCatalog::load_default() must load all 5 MBTs cleanly.
    let catalog = VehicleCatalog::load_default();
    for expected_id in [
        "m1a2_sepv3_abrams",
        "t90m_proryv",
        "leopard_2a7v",
        "t72b3",
        "t55am",
    ] {
        assert!(
            catalog.get(expected_id).is_some() && catalog.geo(expected_id).is_some(),
            "VehicleCatalog::load_default() must load `{expected_id}`, available: {:?}",
            catalog.available_ids()
        );
    }

    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_anchor, driver) = server.join_player_facing(
        DRIVER_UUID,
        "RosterDriver",
        DVec3::new(-20.0, ground_y, 26.0),
        180.0,
        0.0,
    );
    let driver_entity = server.player_entity(driver);

    // Test `/s0 target t90m_proryv` replaces proving ground target with T-90M.
    server.send_command(driver, "s0 target t90m_proryv");
    let target_pkts = server.ticks_all(2);
    let target_vid = server
        .dim_world()
        .resource::<ProvingGroundState>()
        .target_vehicle_id
        .expect("/s0 target t90m_proryv must set target_vehicle_id");
    assert!(
        decode_sector0_packets(&target_pkts)
            .iter()
            .any(|m| matches!(
                m,
                ServerMessage::VehicleSpawn(vs)
                    if vs.vehicle_id == target_vid && vs.spec_id == "t90m_proryv"
            )),
        "/s0 target t90m_proryv must broadcast VehicleSpawn for t90m_proryv"
    );

    struct TankE2eCase {
        id: &'static str,
        spawn_x: f64,
        expected_crew: u8,
        can_neutral_steer: bool,
        has_ess: bool,
        has_hunter_killer: bool,
        has_ir_spotlight: bool,
        expected_main_slots: usize,
        expect_no_rcws: bool,
    }

    let cases = [
        TankE2eCase {
            id: "t90m_proryv",
            spawn_x: -20.0,
            expected_crew: 3,
            can_neutral_steer: false,
            has_ess: true,
            has_hunter_killer: true,
            has_ir_spotlight: false,
            expected_main_slots: 3,
            expect_no_rcws: false,
        },
        TankE2eCase {
            id: "leopard_2a7v",
            spawn_x: -8.0,
            expected_crew: 4,
            can_neutral_steer: true,
            has_ess: false,
            has_hunter_killer: true,
            has_ir_spotlight: false,
            expected_main_slots: 3,
            expect_no_rcws: true,
        },
        TankE2eCase {
            id: "t72b3",
            spawn_x: 10.0,
            expected_crew: 3,
            can_neutral_steer: false,
            has_ess: true,
            has_hunter_killer: false,
            has_ir_spotlight: false,
            expected_main_slots: 3,
            expect_no_rcws: false,
        },
        TankE2eCase {
            id: "t55am",
            spawn_x: 24.0,
            expected_crew: 4,
            can_neutral_steer: false,
            has_ess: true,
            has_hunter_killer: false,
            has_ir_spotlight: true,
            expected_main_slots: 4,
            expect_no_rcws: false,
        },
    ];

    let mut seq = 1_u32;
    for case in &cases {
        // Place driver in clear flat space facing -Z so `/s0 spawn <id>` lands cleanly 6 m ahead.
        {
            let world = server.dim_world();
            let mut tf = world.get_mut::<Transform>(driver_entity).unwrap();
            tf.translation = DVec3::new(case.spawn_x, ground_y, 26.0);
            tf.rotation = mcrs_minecraft_engine_world::entity::physics::Rotation::new(180.0, 0.0);
        }
        server.send_command(driver, &format!("s0 spawn {}", case.id));
        let spawn_pkts = server.ticks_all(2);
        let vid = decode_sector0_packets(&spawn_pkts)
            .into_iter()
            .find_map(|m| match m {
                ServerMessage::VehicleSpawn(vs) if vs.spec_id == case.id => Some(vs.vehicle_id),
                _ => None,
            })
            .unwrap_or_else(|| panic!("/s0 spawn {} must emit VehicleSpawn", case.id));

        server.send_sector0(
            driver,
            &ClientMessage::SeatAction(SeatActionMsg {
                kind: SeatActionKind::Enter,
                vehicle_id: vid,
                seat_id: "driver_main".into(),
            }),
        );
        server.ticks_all(2);

        // Verify crew count, main ammo slot count, and optional absence of RCWS.
        {
            let world = server.dim_world();
            let spec = world.resource::<VehicleCatalog>().get(case.id).unwrap();
            assert_eq!(
                spec.weapons.iter().any(|w| w.role == WeaponRole::RcwsMg),
                !case.expect_no_rcws,
                "{}: RCWS presence mismatch",
                case.id
            );
            let v = world
                .query::<&Vehicle>()
                .iter(world)
                .find(|v| v.id == vid)
                .unwrap();
            assert_eq!(
                v.damage.surviving_crew_count(),
                case.expected_crew,
                "{}: surviving crew count mismatch",
                case.id
            );
            assert_eq!(
                v.per_slot_ammo.len(),
                case.expected_main_slots,
                "{}: per_slot_ammo length mismatch",
                case.id
            );
        }

        // Neutral steer + ESS + IR spotlight test at zero speed.
        let straight_aim = [case.spawn_x as f32, GROUND_SURFACE_Y as f32 + 2.0, -200.0];
        let yaw_before = {
            let world = server.dim_world();
            world
                .query::<&Vehicle>()
                .iter(world)
                .find(|v| v.id == vid)
                .unwrap()
                .chassis
                .yaw_rad
        };
        let mut ess_smoke_seen = false;
        let mut last_state = None;
        for _ in 0..16 {
            seq += 1;
            server.send_sector0(
                driver,
                &ClientMessage::VehicleInput(VehicleInputMsg {
                    vehicle_id: vid,
                    seq,
                    throttle: 0.0,
                    steer: 1.0,
                    brake: false,
                    aim_world: straight_aim,
                    fire_primary: false,
                    fire_secondary: false,
                    selected_ammo_slot: 0,
                    headlights_on: false,
                    stabilizer_on: true,
                    optic_mode: OpticMode::Normal,
                    optic_zoom_index: 0,
                    repair_requested: false,
                    ess_on: true,
                    ir_spotlight_on: true,
                    hunter_killer_active: false,
                    commander_slew_requested: false,
                    commander_aim_world: straight_aim,
                }),
            );
            let pkts = server.ticks_all(1);
            for msg in decode_sector0_packets(&pkts) {
                match msg {
                    ServerMessage::SmokeCloud(c) if c.vehicle_id == vid && !c.blocks_thermal => {
                        ess_smoke_seen = true;
                    }
                    ServerMessage::VehicleState(s) if s.vehicle_id == vid => {
                        last_state = Some(s);
                    }
                    _ => {}
                }
            }
        }
        let state = last_state.expect("expected VehicleState broadcast");
        let yaw_delta = {
            let world = server.dim_world();
            let v = world
                .query::<&Vehicle>()
                .iter(world)
                .find(|v| v.id == vid)
                .unwrap();
            assert_eq!(
                v.ess_active, case.has_ess,
                "{}: ess_active mismatch",
                case.id
            );
            assert_eq!(
                v.ir_spotlight_on, case.has_ir_spotlight,
                "{}: ir_spotlight_on mismatch",
                case.id
            );
            (v.chassis.yaw_rad - yaw_before).abs()
        };
        assert_eq!(
            (state.flags & FLAG_ESS_ACTIVE) != 0,
            case.has_ess,
            "{}: FLAG_ESS_ACTIVE mismatch",
            case.id
        );
        assert_eq!(
            ess_smoke_seen, case.has_ess,
            "{}: ESS smoke emission mismatch",
            case.id
        );
        assert_eq!(
            (state.flags & FLAG_IR_SPOTLIGHT) != 0,
            case.has_ir_spotlight,
            "{}: FLAG_IR_SPOTLIGHT mismatch",
            case.id
        );
        if case.can_neutral_steer {
            assert!(
                yaw_delta > 0.15,
                "{} with can_neutral_steer=true must spin hull in place, yaw_delta={yaw_delta:.4}",
                case.id
            );
        } else {
            assert!(
                yaw_delta < 0.02,
                "{} with can_neutral_steer=false must NOT spin hull in place at 0 speed, yaw_delta={yaw_delta:.4}",
                case.id
            );
        }

        // Leopard 2A7V no-RCWS safety: barrel-side coax MG is disabled so secondary fire spawns nothing cleanly without panic/error.
        if case.expect_no_rcws {
            seq += 1;
            server.send_sector0(
                driver,
                &ClientMessage::VehicleInput(VehicleInputMsg {
                    vehicle_id: vid,
                    seq,
                    throttle: 0.0,
                    steer: 0.0,
                    brake: true,
                    aim_world: straight_aim,
                    fire_primary: false,
                    fire_secondary: true,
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
                    commander_aim_world: straight_aim,
                }),
            );
            let pkts = server.ticks_all(2);
            assert!(
                !decode_sector0_packets(&pkts).iter().any(|m| matches!(
                    m,
                    ServerMessage::ProjectileSpawn(p)
                        if p.owner_vehicle_id == vid && p.shell_id == "762x51_dm41"
                )),
                "Leopard 2A7V barrel-side coax MG must remain disabled on secondary fire"
            );
        }

        // Reset hull/turret orientation to 0 before testing Hunter-Killer gating.
        {
            let world = server.dim_world();
            for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
                if v.id == vid {
                    v.chassis.yaw_rad = 0.0;
                    v.chassis.angular_vel = glam::Vec3::ZERO;
                    v.turret.yaw_rad = 0.0;
                    v.turret.pitch_rad = 0.0;
                    v.turret.prev_chassis_rot = None;
                }
            }
        }
        let right_aim = [
            case.spawn_x as f32 + 120.0,
            GROUND_SURFACE_Y as f32 + 2.0,
            20.0,
        ];
        let mut hk_state = None;
        for step in 0..20_u32 {
            seq += 1;
            server.send_sector0(
                driver,
                &ClientMessage::VehicleInput(VehicleInputMsg {
                    vehicle_id: vid,
                    seq,
                    throttle: 0.0,
                    steer: 0.0,
                    brake: true,
                    aim_world: straight_aim,
                    fire_primary: false,
                    fire_secondary: false,
                    selected_ammo_slot: 0,
                    headlights_on: false,
                    stabilizer_on: true,
                    optic_mode: OpticMode::Normal,
                    optic_zoom_index: 0,
                    repair_requested: false,
                    ess_on: false,
                    ir_spotlight_on: false,
                    hunter_killer_active: true,
                    commander_slew_requested: step == 0,
                    commander_aim_world: right_aim,
                }),
            );
            let pkts = server.ticks_all(1);
            for msg in decode_sector0_packets(&pkts) {
                if let ServerMessage::VehicleState(s) = msg
                    && s.vehicle_id == vid
                {
                    hk_state = Some(s);
                }
            }
        }
        let hk_state = hk_state.expect("expected HK VehicleState");
        let (hk_active, turret_yaw) = {
            let world = server.dim_world();
            let v = world
                .query::<&Vehicle>()
                .iter(world)
                .find(|v| v.id == vid)
                .unwrap();
            (v.hunter_killer_active, v.turret.yaw_rad)
        };
        if case.has_hunter_killer {
            assert!(
                hk_active && (hk_state.flags & FLAG_HUNTER_KILLER) != 0,
                "{} must enable Hunter-Killer",
                case.id
            );
            assert!(
                turret_yaw < -0.35,
                "{} must slew main turret toward commander_aim_world, yaw={turret_yaw:.3}",
                case.id
            );
        } else {
            assert!(
                !hk_active && (hk_state.flags & FLAG_HUNTER_KILLER) == 0,
                "{} without panoramic FLIR/LRF commander optic must reject Hunter-Killer",
                case.id
            );
            assert!(
                turret_yaw.abs() < 0.08,
                "{} rejected Hunter-Killer must NOT slew turret to commander_aim_world, yaw={turret_yaw:.3}",
                case.id
            );
        }

        // T-55AM specific: 4 main ammo slots switch cleanly (`slot 1` = `br412d_aphe`) and IR spotlight toggles off cleanly.
        if case.id == "t55am" {
            for slot in 0_u8..4 {
                seq += 1;
                server.send_sector0(
                    driver,
                    &ClientMessage::VehicleInput(VehicleInputMsg {
                        vehicle_id: vid,
                        seq,
                        throttle: 0.0,
                        steer: 0.0,
                        brake: true,
                        aim_world: straight_aim,
                        fire_primary: false,
                        fire_secondary: false,
                        selected_ammo_slot: slot,
                        headlights_on: false,
                        stabilizer_on: true,
                        optic_mode: OpticMode::Normal,
                        optic_zoom_index: 0,
                        repair_requested: false,
                        ess_on: false,
                        ir_spotlight_on: false,
                        hunter_killer_active: false,
                        commander_slew_requested: false,
                        commander_aim_world: straight_aim,
                    }),
                );
                server.ticks_all(1);
                let world = server.dim_world();
                let v = world
                    .query::<&Vehicle>()
                    .iter(world)
                    .find(|v| v.id == vid)
                    .unwrap();
                assert_eq!(v.selected_ammo_slot, slot, "T-55AM must accept slot {slot}");
                assert!(
                    !v.ir_spotlight_on,
                    "T-55AM IR spotlight must toggle off cleanly"
                );
            }
            server.send_command(driver, "s0 ammo br412d_aphe");
            server.ticks_all(1);
            {
                let world = server.dim_world();
                let mut v = world
                    .query::<&mut Vehicle>()
                    .iter_mut(world)
                    .find(|v| v.id == vid)
                    .unwrap();
                assert_eq!(
                    v.selected_ammo_slot, 1,
                    "/s0 ammo br412d_aphe must select T-55AM slot 1"
                );
                // Simulate reload completion into queued slot 1 (`br412d_aphe`) and verify live firing.
                v.weapon_cooldowns_s[0] = 0.04;
            }
            server.ticks_all(2);
            seq += 1;
            server.send_sector0(
                driver,
                &ClientMessage::VehicleInput(VehicleInputMsg {
                    vehicle_id: vid,
                    seq,
                    throttle: 0.0,
                    steer: 0.0,
                    brake: true,
                    aim_world: straight_aim,
                    fire_primary: true,
                    fire_secondary: false,
                    selected_ammo_slot: 1,
                    headlights_on: false,
                    stabilizer_on: true,
                    optic_mode: OpticMode::Normal,
                    optic_zoom_index: 0,
                    repair_requested: false,
                    ess_on: false,
                    ir_spotlight_on: false,
                    hunter_killer_active: false,
                    commander_slew_requested: false,
                    commander_aim_world: straight_aim,
                }),
            );
            let fire_pkts = server.ticks_all(2);
            assert!(
                decode_sector0_packets(&fire_pkts).iter().any(|m| matches!(
                    m,
                    ServerMessage::ProjectileSpawn(p)
                        if p.owner_vehicle_id == vid && p.shell_id == "br412d_aphe"
                )),
                "T-55AM slot 1 must chamber and fire br412d_aphe cleanly"
            );
        }

        // Exit vehicle before spawning next roster tank.
        server.send_sector0(
            driver,
            &ClientMessage::SeatAction(SeatActionMsg {
                kind: SeatActionKind::Exit,
                vehicle_id: vid,
                seat_id: String::new(),
            }),
        );
        server.ticks_all(1);
    }

    // Verify `/s0 hit hull_carousel_ammo 200` on T-90M target triggers TurretToss (no hardcoded "hull_ammo").
    server.send_command(driver, "s0 hit hull_carousel_ammo 200");
    let hit_pkts = server.ticks_all(2);
    assert!(
        decode_sector0_packets(&hit_pkts).iter().any(|m| matches!(
            m,
            ServerMessage::XRayHit(x)
                if x.target_vehicle_id == target_vid && x.impact_kind == ImpactKind::TurretToss
        )),
        "/s0 hit hull_carousel_ammo must trigger TurretToss on T-90M target"
    );
}

#[test]
fn s0_tab_completion_literals_and_command_execution_e2e() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_anchor, driver) = server.join_player_facing(
        DRIVER_UUID,
        "TabDriver",
        DVec3::new(0.0, ground_y, 26.0),
        180.0,
        0.0,
    );

    let expected_vehicles: Vec<String> = server
        .dim_world()
        .resource::<VehicleCatalog>()
        .available_ids()
        .into_iter()
        .map(str::to_owned)
        .collect();
    assert_eq!(expected_vehicles.len(), 9);

    // 1. Live Tab-completion suggestions via ServerboundCommandSuggestion -> CommandSuggestions.
    let mut query_suggestions = |id: i32, text: &str| -> Vec<String> {
        server.send_packet(
            driver,
            &ServerboundCommandSuggestion {
                id: VarInt(id),
                text: Bounded(text),
            },
        );
        let pkts = server.ticks_all(2);
        pkts.into_iter()
            .find_map(|pkt| match pkt.data {
                PacketPayload::CommandSuggestions(s) if s.id == VarInt(id) => Some(
                    s.suggestions
                        .into_iter()
                        .map(|entry| entry.text.into_owned())
                        .collect(),
                ),
                _ => None,
            })
            .unwrap_or_else(|| panic!("expected CommandSuggestions reply for `{text}`"))
    };
    assert_eq!(query_suggestions(1, "/s0 spawn "), expected_vehicles);
    assert_eq!(query_suggestions(2, "/s0 spawn le"), vec!["leopard_2a7v"]);
    assert_eq!(query_suggestions(3, "/s0 target "), expected_vehicles);
    assert_eq!(
        query_suggestions(4, "/s0 target t"),
        vec!["t55am", "t72b3", "t90m_proryv"]
    );
    let ammo_suggestions = query_suggestions(5, "/s0 ammo ");
    for expected in [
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
    ] {
        assert!(
            ammo_suggestions.iter().any(|s| s == expected),
            "missing /s0 ammo suggestion `{expected}` in {ammo_suggestions:?}"
        );
    }
    let hit_suggestions = query_suggestions(6, "/s0 hit ");
    for expected in [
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
    ] {
        assert!(
            hit_suggestions.iter().any(|s| s == expected),
            "missing /s0 hit suggestion `{expected}` in {hit_suggestions:?}"
        );
    }

    // 2. Execute `/s0 spawn leopard_2a7v` (literal match).
    server.send_command(driver, "s0 spawn leopard_2a7v");
    let pkts = server.ticks_all(2);
    assert!(
        decode_sector0_packets(&pkts).iter().any(|m| matches!(
            m,
            ServerMessage::VehicleSpawn(vs) if vs.spec_id == "leopard_2a7v"
        )),
        "/s0 spawn leopard_2a7v must spawn Leopard 2A7V"
    );

    // 3. Execute `/s0 target t90m_proryv` (literal match).
    server.send_command(driver, "s0 target t90m_proryv");
    let pkts = server.ticks_all(2);
    assert!(
        decode_sector0_packets(&pkts).iter().any(|m| matches!(
            m,
            ServerMessage::VehicleSpawn(vs) if vs.spec_id == "t90m_proryv"
        )),
        "/s0 target t90m_proryv must spawn T-90M target"
    );

    // 4. Execute `/s0 spawn` (bare command defaults to Abrams).
    server.send_command(driver, "s0 spawn");
    let pkts = server.ticks_all(2);
    let abrams_vid = decode_sector0_packets(&pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::VehicleSpawn(vs) if vs.spec_id == "m1a2_sepv3_abrams" => {
                Some(vs.vehicle_id)
            }
            _ => None,
        })
        .expect("/s0 spawn (no arg) must spawn default m1a2_sepv3_abrams");

    // 5. Execute `/s0 spawn unknown_xyz` (fallback Word arg -> helpful error, no spawn).
    server.send_command(driver, "s0 spawn unknown_xyz");
    let pkts = server.ticks_all(2);
    assert!(
        !decode_sector0_packets(&pkts)
            .iter()
            .any(|m| matches!(m, ServerMessage::VehicleSpawn(_))),
        "/s0 spawn unknown_xyz must not spawn a vehicle"
    );
    assert!(
        pkts.iter().any(|pkt| match &pkt.data {
            PacketPayload::SystemChat(chat) => String::from_utf8_lossy(chat.content.as_bytes())
                .contains("Unknown vehicle `unknown_xyz`"),
            _ => false,
        }),
        "/s0 spawn unknown_xyz must return helpful Unknown vehicle error message"
    );

    // 6. Enter spawned Abrams, test `/s0 ammo he` (literal), `/s0 ammo m908_he` (Word fallback),
    //    `/s0 hit engine 200` (literal + float), and `/s0 hit engine` (literal default damage 50).
    server.send_sector0(
        driver,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: abrams_vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(1);

    let engine_hp = |server: &mut TestServer| -> f32 {
        let world = server.dim_world();
        world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == abrams_vid)
            .and_then(|v| v.damage.modules.iter().find(|m| m.id == "engine"))
            .map(|m| m.hp)
            .expect("Abrams engine module exists")
    };
    let initial_engine_hp = engine_hp(&mut server);

    server.send_command(driver, "s0 ammo he");
    server.ticks_all(2);
    let slot_after_he = {
        let world = server.dim_world();
        world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == abrams_vid)
            .map(|v| v.selected_ammo_slot)
            .expect("Abrams exists")
    };
    assert_eq!(slot_after_he, 2, "/s0 ammo he must select Abrams HE slot 2");

    server.send_command(driver, "s0 ammo 0");
    server.ticks_all(2);
    let slot_after_0 = {
        let world = server.dim_world();
        world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == abrams_vid)
            .map(|v| v.selected_ammo_slot)
            .expect("Abrams exists")
    };
    assert_eq!(slot_after_0, 0, "/s0 ammo 0 must select slot 0");

    server.send_command(driver, "s0 ammo m908_he");
    server.ticks_all(2);
    let slot_after_shell_id = {
        let world = server.dim_world();
        world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == abrams_vid)
            .map(|v| v.selected_ammo_slot)
            .expect("Abrams exists")
    };
    assert_eq!(
        slot_after_shell_id, 2,
        "/s0 ammo m908_he must still resolve via fallback Word argument"
    );

    server.send_command(driver, "s0 hit engine 200");
    server.ticks_all(2);
    let hp_after_200 = engine_hp(&mut server);
    assert!(
        (hp_after_200 - (initial_engine_hp - 200.0).max(0.0)).abs() < 0.01,
        "/s0 hit engine 200 must subtract 200 HP: initial={initial_engine_hp}, after={hp_after_200}"
    );

    server.send_command(driver, "s0 hit engine");
    server.ticks_all(2);
    let hp_after_default = engine_hp(&mut server);
    assert!(
        (hp_after_default - (hp_after_200 - 50.0).max(0.0)).abs() < 0.01,
        "/s0 hit engine (default damage) must subtract 50 HP: before={hp_after_200}, after={hp_after_default}"
    );
}

#[test]
fn twenty_one_clustered_vehicles_stay_within_tick_budget_and_wake_on_pit() {
    let mut server = TestServer::start();
    let (_, driver) = server.join_player(
        DRIVER_UUID,
        "Driver",
        DVec3::new(-8.0, f64::from(GROUND_SURFACE_Y), -8.0),
    );
    server.ticks_all(3);

    // Spawn 21 mixed vehicles in a clustered grid plus 14 infantry NPCs (matching playtest report).
    let specs = [
        "leopard_2a7v",
        "t72b3",
        "t90m_proryv",
        "msta_s_2s19m2",
        "m142_himars",
        "bm21_grad",
        "pzh_2000",
        "t55am",
        "m1a2_sepv3_abrams",
    ];
    let mut spawned_ids = Vec::new();
    {
        let world = server.dim_world();
        let catalog = world
            .resource::<sector0_server::vehicle_plugin::VehicleCatalog>()
            .clone();
        for i in 0..21_usize {
            let col = (i % 5) as f64;
            let row = (i / 5) as f64;
            let pos = glam::DVec3::new(
                -16.0 + col * 9.0,
                f64::from(GROUND_SURFACE_Y),
                -16.0 + row * 10.0,
            );
            let spec_id = specs[i % specs.len()];
            let spec = catalog.get(spec_id).expect("vehicle spec loaded");
            let vid = world
                .resource_mut::<sector0_server::vehicle_plugin::NextIds>()
                .alloc_vehicle();
            let veh = Vehicle::new(vid, spec, pos, 0.0);
            let ent = world.spawn(veh).id();
            world
                .resource_mut::<sector0_server::vehicle_plugin::VehicleIndex>()
                .0
                .insert(vid, ent);
            spawned_ids.push(vid);
        }
        for i in 0..14_usize {
            let pos = glam::DVec3::new(
                -18.0 + (i % 7) as f64 * 4.0,
                f64::from(GROUND_SURFACE_Y),
                34.0 + (i / 7) as f64 * 4.0,
            );
            let next_npc_id = world
                .resource_mut::<sector0_server::vehicle_plugin::NextIds>()
                .alloc_npc();
            world.spawn(sector0_server::npc_plugin::RagdollNpc::new(
                next_npc_id,
                pos,
                0.0,
            ));
        }
    }
    server.ticks_all(25);

    // Board the first spawned vehicle (Leopard 2A7V at (-16, ground, -16)) with a clear -Z lane.
    let drive_vid = spawned_ids[0];
    let drive_start_pos = {
        let world = server.dim_world();
        world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == drive_vid)
            .expect("drive vehicle exists")
            .chassis
            .pos
    };
    {
        let world = server.dim_world();
        for (owner, mut tf) in world
            .query_filtered::<(&Owner, &mut Transform), With<Player>>()
            .iter_mut(world)
        {
            if owner.0 == driver {
                tf.translation = DVec3::new(
                    drive_start_pos.x + 2.6,
                    f64::from(GROUND_SURFACE_Y),
                    drive_start_pos.z,
                );
                tf.rotation =
                    mcrs_minecraft_engine_world::entity::physics::Rotation::new(90.0, 0.0);
            }
        }
    }
    server.send_sector0(
        driver,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: drive_vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(2);

    let t0 = std::time::Instant::now();
    for seq in 1..=40_u32 {
        server.send_sector0(
            driver,
            &ClientMessage::VehicleInput(VehicleInputMsg {
                vehicle_id: drive_vid,
                seq,
                throttle: 1.0,
                steer: 0.15,
                brake: false,
                aim_world: [
                    drive_start_pos.x as f32,
                    GROUND_SURFACE_Y as f32 + 1.5,
                    (drive_start_pos.z - 80.0) as f32,
                ],
                fire_primary: false,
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
                commander_aim_world: [0.0; 3],
            }),
        );
        server.ticks_all(1);
    }
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let avg_ms_per_tick = elapsed_ms / 40.0;

    let drive_end = {
        let world = server.dim_world();
        world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == drive_vid)
            .expect("drive vehicle exists")
            .chassis
            .clone()
    };
    let moved_m = (drive_end.pos.x - drive_start_pos.x).hypot(drive_end.pos.z - drive_start_pos.z);
    let speed_mps = drive_end.vel.x.hypot(drive_end.vel.z);
    assert!(
        moved_m > 3.0 && speed_mps > 2.0,
        "driven Leopard must accelerate smoothly (moved={moved_m:.2}m, speed={speed_mps:.2}m/s)"
    );

    // Sleeping-vehicle wake-up invariant: digging a pit under a parked sleeping tank must wake it and drop it in.
    let parked_vid = spawned_ids[10];
    let parked_pos = {
        let world = server.dim_world();
        world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == parked_vid)
            .expect("parked vehicle exists")
            .chassis
            .pos
    };
    assert!(
        (parked_pos.y - f64::from(GROUND_SURFACE_Y)).abs() < 0.25,
        "parked tank must remain grounded on flat terrain: y={}",
        parked_pos.y
    );
    {
        let world = server.dim_world();
        let dim = world
            .query_filtered::<Entity, With<WorldDim>>()
            .single(world)
            .expect("single world dim");
        let cx = parked_pos.x.floor() as i32;
        let cz = parked_pos.z.floor() as i32;
        for dx in -4..=4 {
            for dz in -5..=5 {
                for dy in -2..=0 {
                    world.write_message(
                        mcrs_minecraft_engine_world::block_update::BlockSetRequest {
                            dimension: dim,
                            pos: BlockPos::new(cx + dx, GROUND_SURFACE_Y - 1 + dy, cz + dz),
                            new_state: BlockStateId::AIR,
                            flags: mcrs_minecraft_simulation::BlockUpdateFlags::CLIENTS,
                            recursion_left: 0,
                        },
                    );
                }
            }
        }
    }
    server.ticks_all(30);
    let parked_after_pit = {
        let world = server.dim_world();
        world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == parked_vid)
            .expect("parked vehicle exists")
            .chassis
            .pos
    };
    assert!(
        parked_after_pit.y < f64::from(GROUND_SURFACE_Y) - 0.5,
        "sleeping parked tank must wake up and fall when terrain underneath is excavated: y={}",
        parked_after_pit.y
    );

    assert!(
        avg_ms_per_tick < 25.0,
        "21 vehicles + 14 NPCs must run well under 50 ms tick budget (got {avg_ms_per_tick:.2} ms/tick)"
    );
}

#[test]
fn burning_wreck_cookoff_pops_emit_cue_without_blast_wave() {
    use sector0_protocol::messages::VehicleCueKind;

    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_anchor, _observer) = server.join_player(
        DRIVER_UUID,
        "WreckObserver",
        DVec3::new(0.0, ground_y, 18.0),
    );
    let target_vid = {
        let world = server.dim_world();
        world
            .resource::<ProvingGroundState>()
            .target_vehicle_id
            .expect("target Abrams")
    };
    {
        let world = server.dim_world();
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == target_vid {
                v.damage.knocked_out = true;
                v.damage.fuel_fire_active = true;
                v.wreck_cookoff_timer_s = 0.05;
            }
        }
    }

    let msgs = decode_sector0_packets(&server.ticks_all(120));
    let cookoff_pops = msgs
        .iter()
        .filter(|m| {
            matches!(
                m,
                ServerMessage::VehicleCue(c)
                    if c.vehicle_id == target_vid && c.kind == VehicleCueKind::CookoffPop
            )
        })
        .count();
    let blast_waves = msgs
        .iter()
        .filter(|m| matches!(m, ServerMessage::BlastWaveEvent(_)))
        .count();
    assert!(
        cookoff_pops >= 2,
        "burning knocked-out wreck must keep emitting periodic CookoffPop cues, got {cookoff_pops}"
    );
    assert_eq!(
        blast_waves, 0,
        "periodic wreck cookoff pops must NOT broadcast BlastWaveEvent concussion (got {blast_waves})"
    );
}

#[test]
fn creative_player_survives_direct_explosion_while_receiving_blast_wave() {
    use mcrs_minecraft_game_mode::PlayerGameMode;
    use sector0_medical::{BodyZone, LifeState, PlayerMedicalState};
    use sector0_protocol::messages::BLAST_SOURCE_EXPLOSION;
    use sector0_server::medical_plugin::{PlayerMedical, PlayerMedicalDamageEvent};

    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_anchor, creative_sess) = server.join_player(
        GUNNER2_UUID,
        "CreativeObserver",
        DVec3::new(0.0, ground_y, -15.0),
    );
    let player_ent = server.player_entity(creative_sess);
    let (shooter_vid, he_shell) = {
        let world = server.dim_world();
        world
            .entity_mut(player_ent)
            .insert(PlayerGameMode(GameMode::Creative));
        let vid = world
            .resource::<ProvingGroundState>()
            .player_vehicle_id
            .expect("player Abrams");
        let spec = world
            .resource::<VehicleCatalog>()
            .get("m1a2_sepv3_abrams")
            .expect("abrams spec");
        let shell = spec
            .find_shell("120mm_m830a1_mpat")
            .or_else(|| spec.shells.iter().find(|s| s.explosive_mass_kg > 1.0))
            .expect("HE/MPAT shell")
            .clone();
        (vid, shell)
    };

    // Fire a live explosive shell straight into the ground 2 m in front of the Creative player,
    // AND inject a direct 120-damage PlayerMedicalDamageEvent to verify both explosion & medical guards.
    server.dim_world().write_message(SpawnProjectileRequest {
        owner_vehicle_id: shooter_vid,
        shooter_player: None,
        shell: he_shell,
        origin: glam::DVec3::new(0.0, ground_y + 4.0, -17.0),
        dir: glam::DVec3::new(0.0, -1.0, 0.0),
        seed: 4242,
    });
    server
        .dim_world()
        .write_message(PlayerMedicalDamageEvent::simple(
            player_ent,
            BodyZone::Thorax,
            120.0,
            sector0_medical::DamageCause::Blast,
            [0.0, 5.0, 0.0],
        ));

    let msgs = decode_sector0_packets(&server.ticks_all(8));
    let got_blast_wave = msgs.iter().any(|m| {
        matches!(
            m,
            ServerMessage::BlastWaveEvent(b) if b.source_kind == BLAST_SOURCE_EXPLOSION
        )
    });
    assert!(
        got_blast_wave,
        "Creative-mode player must STILL receive BlastWaveEvent concussion from nearby HE detonation"
    );

    let med = server
        .dim_world()
        .get::<PlayerMedical>(player_ent)
        .expect("PlayerMedical")
        .0
        .clone();
    let baseline = PlayerMedicalState::default();
    assert_eq!(
        med.life_state,
        LifeState::Alive,
        "Creative-mode player must remain Alive after direct HE detonation"
    );
    for zone in BodyZone::ALL {
        assert!(
            (med.zone(zone).hp - baseline.zone(zone).hp).abs() < 1e-4,
            "Creative-mode player zone {zone:?} must remain at full HP ({} vs {})",
            med.zone(zone).hp,
            baseline.zone(zone).hp
        );
    }
}

#[test]
fn vehicle_and_npc_stay_frozen_over_unloaded_chunks() {
    use sector0_vehicle_physics::DetachedTurretState;

    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_anchor, _sess) =
        server.join_player(DRIVER_UUID, "FarObserver", DVec3::new(0.0, ground_y, 18.0));

    let far_veh_pos = glam::DVec3::new(400.0, ground_y, -400.0);
    let far_turret_pos = glam::DVec3::new(400.0, ground_y + 2.5, -400.0);
    let far_npc_pos = glam::DVec3::new(405.0, ground_y, -400.0);

    let (target_vid, npc_id) = {
        let world = server.dim_world();
        let vid = world
            .resource::<ProvingGroundState>()
            .target_vehicle_id
            .expect("target Abrams");
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == vid {
                v.chassis.pos = far_veh_pos;
                v.chassis.vel = glam::DVec3::ZERO;
                v.detached_turret = Some(DetachedTurretState {
                    pos: far_turret_pos,
                    linear_vel: glam::Vec3::ZERO,
                    angular_vel: glam::Vec3::ZERO,
                    yaw_rad: 0.0,
                    pitch_rad: 0.0,
                    roll_rad: 0.0,
                    resting: false,
                });
            }
        }
        let mut first_npc = None;
        if let Some(mut npc) = world.query::<&mut RagdollNpc>().iter_mut(world).next() {
            npc.pos = far_npc_pos;
            npc.vel = glam::Vec3::ZERO;
            first_npc = Some(npc.npc_id);
        }
        (vid, first_npc.expect("at least one proving ground NPC"))
    };

    // 40 ticks (2.0 s): unfrozen gravity would drop > 19 m into the void.
    server.ticks_all(40);

    let (veh_pos, veh_vel, turret_pos, npc_pos) = {
        let world = server.dim_world();
        let (veh_pos, veh_vel, turret_pos) = {
            let veh = world
                .query::<&Vehicle>()
                .iter(world)
                .find(|v| v.id == target_vid)
                .expect("target vehicle");
            (
                veh.chassis.pos,
                veh.chassis.vel,
                veh.detached_turret.expect("detached turret").pos,
            )
        };
        let npc_pos = world
            .query::<&RagdollNpc>()
            .iter(world)
            .find(|n| n.npc_id == npc_id)
            .expect("tracked NPC")
            .pos;
        (veh_pos, veh_vel, turret_pos, npc_pos)
    };
    assert_eq!(
        veh_pos.y, far_veh_pos.y,
        "vehicle over unloaded chunk must stay frozen at exact Y (got {veh_pos:?})"
    );
    assert_eq!(
        veh_vel,
        glam::DVec3::ZERO,
        "frozen vehicle velocity must stay zero over unloaded chunk"
    );
    assert_eq!(
        turret_pos.y, far_turret_pos.y,
        "detached turret over unloaded chunk must stay frozen at exact Y (got {turret_pos:?})"
    );
    assert_eq!(
        npc_pos.y, far_npc_pos.y,
        "NPC over unloaded chunk must stay frozen at exact Y (got {npc_pos:?})"
    );
}

#[test]
fn late_joiner_gets_detached_turret_stale_input_expires_and_idle_broadcasts_throttle() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_acc1, driver) =
        server.join_player(DRIVER_UUID, "Driver", DVec3::new(0.0, ground_y, 2.5));
    server.ticks_all(30);

    // 1) Idle unmanned parked vehicles must throttle VehicleState broadcasts (~2 Hz keepalive)
    //    instead of spamming 20 Hz when nothing changes.
    let target_vid = {
        let world = server.dim_world();
        world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == 2)
            .expect("target vehicle 2")
            .id
    };
    let idle_pkts = server.ticks_all(20);
    let idle_count = decode_sector0_packets(&idle_pkts)
        .into_iter()
        .filter(|m| matches!(m, ServerMessage::VehicleState(s) if s.vehicle_id == target_vid))
        .count();
    assert!(
        (1..=4).contains(&idle_count),
        "idle parked unmanned vehicle should broadcast ~2 Hz (1..=4 in 20 ticks), got {idle_count}"
    );

    // 2) Attach a detached turret on vehicle 2, then join a late player -> must receive TurretDetach.
    {
        let world = server.dim_world();
        for mut v in world.query::<&mut Vehicle>().iter_mut(world) {
            if v.id == target_vid {
                v.damage.turret_detached = true;
                v.detached_turret = Some(sector0_vehicle_physics::DetachedTurretState {
                    pos: v.chassis.pos + glam::DVec3::Y * 2.0,
                    linear_vel: glam::Vec3::ZERO,
                    angular_vel: glam::Vec3::ZERO,
                    yaw_rad: 0.0,
                    pitch_rad: 0.0,
                    roll_rad: 0.0,
                    resting: true,
                });
            }
        }
    }
    let late_uuid = Uuid::from_u128(0xFEED_FACE_1234_5678);
    let late_sess = server
        .app
        .world_mut()
        .resource_mut::<PlayerSessionCounter>()
        .next();
    let late_anchor = server
        .app
        .world_mut()
        .spawn((
            GameProfile {
                id: late_uuid,
                username: "LateJoiner".into(),
                properties: Vec::new(),
            },
            SessionBundle::placed(late_sess, SessionPlacement::new(Place::Joining(server.dim), 0)),
        ))
        .id();
    server.app.world_mut().spawn(HostAnchorRef(late_anchor));
    let late_snap = PersistedSnapshot::joining_player(
        late_uuid,
        "LateJoiner".into(),
        DVec3::new(4.0, ground_y, 6.0),
        Vec2::ZERO,
        None,
    );
    assert!(server
        .app
        .world_mut()
        .resource_mut::<DimInputs>()
        .send_control(
            server.dim,
            ToDim::Spawn(InboundPlayerSpawn {
                session: late_sess,
                snapshot: late_snap,
                dimensions: Vec::new().into(),
            }),
        ));
    let join_pkts = server.ticks_all(2);
    let late_pkts: Vec<_> = join_pkts
        .into_iter()
        .filter(|p| p.session == late_sess)
        .collect();
    assert!(
        decode_sector0_packets(&late_pkts)
            .iter()
            .any(|m| matches!(m, ServerMessage::TurretDetach(td) if td.vehicle_id == target_vid)),
        "late joiner must receive TurretDetach for already-blown turret"
    );

    // 3) Out-of-order seq rejection & dead-man stale input timeout (30 ticks without fresh input).
    let player_vid = 1_u32;
    server.send_sector0(
        driver,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: player_vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(2);
    let mk_in = |seq: u32, throttle: f32, brake: bool| {
        ClientMessage::VehicleInput(VehicleInputMsg {
            vehicle_id: player_vid,
            seq,
            throttle,
            steer: 0.0,
            brake,
            aim_world: [0.0, (ground_y + 2.0) as f32, -40.0],
            fire_primary: false,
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
            commander_aim_world: [0.0; 3],
        })
    };
    // Send seq=5 throttle=1.0, then older out-of-order seq=2 throttle=0.0 -> must stay throttle=1.0.
    server.send_sector0(driver, &mk_in(5, 1.0, false));
    server.send_sector0(driver, &mk_in(2, 0.0, true));
    server.ticks_all(1);
    let thr_after_ooo = {
        let world = server.dim_world();
        world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == player_vid)
            .unwrap()
            .driver_control
            .as_ref()
            .unwrap()
            .throttle
    };
    assert!(
        thr_after_ooo > 0.9,
        "older out-of-order VehicleInput seq must be ignored, got throttle={thr_after_ooo}"
    );

    // Advance 35 ticks without further input -> stale dead-man brake must engage & zero throttle.
    server.ticks_all(35);
    let (stale_thr, stale_brake) = {
        let world = server.dim_world();
        let c = world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == player_vid)
            .unwrap()
            .driver_control
            .as_ref()
            .unwrap();
        (c.throttle, c.brake)
    };
    assert_eq!(stale_thr, 0.0, "stale input must zero throttle");
    assert!(stale_brake, "stale input must engage brake");
}
