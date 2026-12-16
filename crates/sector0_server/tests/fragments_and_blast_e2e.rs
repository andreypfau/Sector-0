#![recursion_limit = "256"]

use std::path::PathBuf;
use std::sync::Arc;

use bevy_app::{App, TaskPoolOptions, TaskPoolPlugin};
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
use glam::{DVec3 as GlamDVec3, Vec3 as GlamVec3};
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
    PacketPayload, PersistedSnapshot, PlayerOpLevel,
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
use mcrs_minecraft_game_mode::GameMode;
use mcrs_minecraft_heightmap::{
    MotionHeightmap, NoLeavesHeightmap, SolidHeightmap, SurfaceHeightmap,
};
use mcrs_minecraft_item::{ItemDefinitions, Items};
use mcrs_minecraft_network::metrics::PacketDispatcher;
use mcrs_minecraft_network::{ConnectionState, Instant};
use mcrs_minecraft_protocol::packets::common;
use mcrs_minecraft_protocol::packets::table::row_of;
use mcrs_minecraft_protocol::uuid::Uuid;
use mcrs_minecraft_protocol::{Bounded, Decode, Encode, Packet, VarInt};
use mcrs_minecraft_protocol_game::serverbound::ServerboundPlayerLoaded;
use mcrs_minecraft_protocol_game::table::game_clientbound;
use mcrs_minecraft_registries::{Declaration, Registries, Resolver};
use mcrs_minecraft_resource::{ResourceKeyBuf, rl};
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::{BlockPos, BlockStateId, LocalPos, SectionPos};

use sector0_ballistics::ProjectileState;
use sector0_data::ammo::{ShellDef, ShellKind};
use sector0_data::uav::FragmentProfileDef;
use sector0_medical::{BodyZone, LifeState, PlayerMedicalState};
use sector0_protocol::decode_server;
use sector0_protocol::messages::{
    BLAST_SOURCE_GRENADE_BLAST, BLAST_SOURCE_SHAHED_DETONATION, DecalKind, NpcPosture,
    SeatActionKind, SeatActionMsg, ServerMessage,
};
use sector0_server::Sector0ServerPlugin;
use sector0_server::ballistics_plugin::{
    ActiveProjectile, ActiveProjectiles, CustomFragmentBurst, FRAGMENT_MAX_AGE_S, FragmentMeta,
    MAX_ACTIVE_FRAGMENTS, PendingFragmentBursts,
};
use sector0_server::destruct_plugin::{ActiveFuelFirePatches, ExplosionRequest, FuelFirePatch};
use sector0_server::intel_plugin::TEAM_FRIENDLY;
use sector0_server::medical_plugin::PlayerMedical;
use sector0_server::npc_plugin::{RagdollNpc, spawn_ragdoll_npc};
use sector0_server::proving_ground::GROUND_SURFACE_Y;
use sector0_server::vehicle_plugin::{
    NextIds, Vehicle, VehicleCatalog, VehicleIndex, spawn_vehicle_with_team,
};

const OPERATOR_UUID: Uuid = Uuid::from_u128(0x000F_0001_0001);
const VICTIM_A_UUID: Uuid = Uuid::from_u128(0x000F_0001_0002);
const VICTIM_B_UUID: Uuid = Uuid::from_u128(0x000F_0001_0003);
const VICTIM_C_UUID: Uuid = Uuid::from_u128(0x000F_0001_0004);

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
        "minecraft:coarse_dirt",
        "minecraft:cobblestone",
        "minecraft:tuff",
        "minecraft:cracked_stone_bricks",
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
        server.load_flat_columns(-4..=4, -4..=4);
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
        world.write_message(mcrs_minecraft_engine_world::block_update::BlockSetRequest {
            dimension: dim,
            pos: BlockPos::new(x, y, z),
            new_state: state,
            flags: mcrs_minecraft_simulation::BlockUpdateFlags::CLIENTS,
            recursion_left: 0,
        });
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

    fn player_entity(&mut self, session: PlayerSession) -> Entity {
        let world = self.dim_world();
        world
            .query_filtered::<(Entity, &Owner), With<Player>>()
            .iter(world)
            .find(|(_, owner)| owner.0 == session)
            .map(|(e, _)| e)
            .expect("player exists in dim")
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

    fn send_sector0(&mut self, session: PlayerSession, msg: &sector0_protocol::ClientMessage) {
        let bytes = sector0_protocol::encode_client(msg).expect("client msg encodes");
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

    fn spawn_npc(&mut self, pos: GlamDVec3, yaw_rad: f32) -> u32 {
        let world = self.dim_world();
        world
            .run_system_once(
                move |mut commands: bevy_ecs::prelude::Commands,
                      mut next_ids: bevy_ecs::prelude::ResMut<NextIds>,
                      mut packets: bevy_ecs::prelude::MessageWriter<OutboundPlayerPacket>| {
                    spawn_ragdoll_npc(&mut commands, &mut next_ids, &mut packets, &[], pos, yaw_rad)
                },
            )
            .expect("spawn npc system runs")
    }

    fn npc_clone(&mut self, npc_id: u32) -> RagdollNpc {
        let world = self.dim_world();
        world
            .query::<&RagdollNpc>()
            .iter(world)
            .find(|n| n.npc_id == npc_id)
            .expect("npc exists")
            .clone()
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

    fn enter_vehicle(&mut self, session: PlayerSession, vehicle_id: u32, seat_id: &str) {
        let veh_pos = self.vehicle_clone(vehicle_id).chassis.pos;
        let stand = DVec3::new(veh_pos.x + 2.8, veh_pos.y, veh_pos.z);
        let world = self.dim_world();
        for (owner, mut tf) in world
            .query_filtered::<(&Owner, &mut Transform), With<Player>>()
            .iter_mut(world)
        {
            if owner.0 == session {
                tf.translation = stand;
            }
        }
        self.send_sector0(
            session,
            &sector0_protocol::ClientMessage::SeatAction(SeatActionMsg {
                vehicle_id,
                seat_id: seat_id.into(),
                kind: SeatActionKind::Enter,
            }),
        );
        self.ticks_all(2);
        assert!(self.vehicle_clone(vehicle_id).seats.contains_key(seat_id));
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

fn m67_fragment_profile() -> FragmentProfileDef {
    FragmentProfileDef {
        ground_count: 55,
        airburst_count: 55,
        speed_min_mps: 1100.0,
        speed_max_mps: 1450.0,
        drag_min_inv_m: 0.017,
        drag_max_inv_m: 0.017,
        hitbox_radius_m: 0.055,
        mass_min_g: 3.0,
        mass_max_g: 15.0,
        rha_pen_min_mm: 5.0,
        rha_pen_max_mm: 7.0,
    }
}

fn f1_fragment_profile() -> FragmentProfileDef {
    FragmentProfileDef {
        ground_count: 72,
        airburst_count: 72,
        speed_min_mps: 850.0,
        speed_max_mps: 1150.0,
        drag_min_inv_m: 0.014,
        drag_max_inv_m: 0.014,
        hitbox_radius_m: 0.060,
        mass_min_g: 5.0,
        mass_max_g: 20.0,
        rha_pen_min_mm: 6.0,
        rha_pen_max_mm: 9.0,
    }
}

fn placeholder_frag_shell() -> ShellDef {
    ShellDef {
        id: "f1_frag".into(),
        display_name: "F-1 Fragment".into(),
        kind: ShellKind::He,
        caliber_mm: 0.0,
        mass_kg: 0.012,
        muzzle_velocity_mps: 1000.0,
        pen_0deg_mm: 9.0,
        pen_60deg_mm: 5.0,
        normalization_deg: 0.0,
        ricochet_start_deg: 75.0,
        ricochet_guaranteed_deg: 85.0,
        explosive_mass_kg: 0.0,
        blast_radius_m: 0.0,
        spall_cone_deg: 0.0,
        spall_rays: 0,
        drag_coeff: 0.014,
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

#[test]
fn one_block_voxel_wall_completely_blocks_55_m67_spherical_fragments() {
    assert_eq!(MAX_ACTIVE_FRAGMENTS, 384);
    assert!((FRAGMENT_MAX_AGE_S - 1.60).abs() < 1e-4);

    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);

    // Build a 1-block-thick brick wall at x in 32..=48, z = -10, y in GROUND_SURFACE_Y..=(GROUND_SURFACE_Y + 4).
    for x in 32..=48 {
        for y in GROUND_SURFACE_Y..=(GROUND_SURFACE_Y + 4) {
            server.set_block(x, y, -10, "minecraft:bricks");
        }
    }
    server.ticks_all(1);

    // Protected player and NPC right behind the 1-block wall at z = -11.6.
    let protected_sess = server.join_player_facing(
        VICTIM_A_UUID,
        "BehindWall",
        DVec3::new(40.0, ground_y, -11.6),
        0.0,
        0.0,
    );
    let protected_ent = server.player_entity(protected_sess);
    let protected_npc_id = server.spawn_npc(GlamDVec3::new(41.5, ground_y, -11.6), 0.0);

    // Unprotected NPC on the front (open) side of the wall at z = -5.5 to prove M67 fragments are active.
    let open_npc_id = server.spawn_npc(GlamDVec3::new(40.0, ground_y, -5.5), 0.0);
    let open_npc_b = server.spawn_npc(GlamDVec3::new(38.0, ground_y, -6.5), 0.0);

    // Queue spherical 55-fragment M67 burst at (40.0, ground_y + 1.0, -7.8) in front of the z = -10 wall.
    server
        .dim_world()
        .resource_mut::<PendingFragmentBursts>()
        .0
        .push(CustomFragmentBurst {
            origin: GlamDVec3::new(40.0, ground_y + 1.0, -7.8),
            normal: GlamVec3::Y,
            spherical: true,
            profile: m67_fragment_profile(),
            owner_entity: None,
            team_id: TEAM_FRIENDLY,
        });

    let pkts = server.ticks_all(12);
    let msgs = decode_sector0_packets(&pkts);

    let baseline = PlayerMedicalState::new();
    let protected_med = server
        .dim_world()
        .get::<PlayerMedical>(protected_ent)
        .unwrap()
        .0
        .clone();
    assert_eq!(protected_med.life_state, LifeState::Alive);
    assert!(
        (protected_med.total_hp() - baseline.total_hp()).abs() < 1e-4,
        "1-block wall must block all 55 spherical M67 fragments from damaging player behind wall: {protected_med:?}"
    );

    let protected_npc = server.npc_clone(protected_npc_id);
    assert!(
        (protected_npc.medical.total_hp() - baseline.total_hp()).abs() < 1e-4,
        "1-block wall must block all 55 M67 fragments from damaging NPC behind wall, total_hp={}",
        protected_npc.medical.total_hp()
    );
    assert_eq!(protected_npc.posture, NpcPosture::Standing);

    let saw_wall_shrapnel_decal = msgs.iter().any(|m| {
        matches!(
            m,
            ServerMessage::BlockDecalBatch(b)
                if b.decals
                    .iter()
                    .any(|d| d.kind == DecalKind::ShrapnelChips && d.pos[2] == -10)
        )
    });
    assert!(
        saw_wall_shrapnel_decal,
        "M67 fragments stopping on the front face of the 1-block wall (z=-10) must stamp ShrapnelChips decals; open NPCs: {} & {}",
        server.npc_clone(open_npc_id).medical.total_hp(),
        server.npc_clone(open_npc_b).medical.total_hp()
    );
}

#[test]
fn open_field_f1_fragments_at_12m_hit_targets_via_capsule_with_accurate_body_zones() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);

    let target_sess = server.join_player_facing(
        OPERATOR_UUID,
        "FragTarget",
        DVec3::new(-40.0, ground_y, 20.0),
        0.0,
        0.0,
    );
    let target_ent = server.player_entity(target_sess);

    // 1) Real open-field F-1 burst (72 fragments, capsule radius 0.06 m) around (40, ground_y, 20)
    //    with a ring of 12 NPCs at exactly 12.0 m distance -> multiple NPCs take physical shrapnel hits.
    let mut ring_npcs = Vec::new();
    for i in 0..12 {
        let ang = (i as f64 / 12.0) * std::f64::consts::TAU;
        let pos = GlamDVec3::new(40.0 + 12.0 * ang.cos(), ground_y, 20.0 + 12.0 * ang.sin());
        ring_npcs.push(server.spawn_npc(pos, 0.0));
    }
    server
        .dim_world()
        .resource_mut::<PendingFragmentBursts>()
        .0
        .push(CustomFragmentBurst {
            origin: GlamDVec3::new(40.0, ground_y + 0.15, 20.0),
            normal: GlamVec3::Y,
            spherical: false,
            profile: f1_fragment_profile(),
            owner_entity: None,
            team_id: TEAM_FRIENDLY,
        });
    server.ticks_all(4);

    let hit_ring_count = ring_npcs
        .iter()
        .filter(|&&id| server.npc_clone(id).medical.total_hp() < 440.0)
        .count();
    assert!(
        hit_ring_count >= 2,
        "72 open-field F-1 fragments must strike multiple targets at 12 m, got {hit_ring_count}/12"
    );

    // 2) Verify exact BodyZone discrimination by hit height (Head / Thorax / Legs) AND 0.06 m
    //    capsule hitbox radius at 12 m for both Player and RagdollNpc.
    let npc_head_id = server.spawn_npc(GlamDVec3::new(-40.0, ground_y, -20.0), 0.0);
    let npc_legs_id = server.spawn_npc(GlamDVec3::new(-46.0, ground_y, -20.0), 0.0);

    let spawn_f1_frag = |world: &mut World, id: u32, origin: GlamDVec3, dir: GlamDVec3| {
        let shell = placeholder_frag_shell();
        let mut state = ProjectileState::new(origin, dir.normalize() * 980.0, 0.014);
        state.age_s = 0.0;
        world
            .resource_mut::<ActiveProjectiles>()
            .0
            .push(ActiveProjectile {
                id,
                owner_vehicle_id: 0,
                owner_team_id: TEAM_FRIENDLY,
                shooter_player: None,
                shell,
                state,
                seed: u64::from(id) * 97 + 13,
                bounces: 0,
                is_fragment: true,
                ignore_vehicle_id: None,
                max_age_s: FRAGMENT_MAX_AGE_S,
                fragment_meta: Some(FragmentMeta {
                    hitbox_radius_m: 0.060,
                    mass_g: 14.0,
                    initial_speed_mps: 1050.0,
                    rha_pen_mm: 8.0,
                }),
            });
    };

    // Case 2a: Player grazing hit at 12 m using 0.060 m capsule (offset 0.42 m: outside r_body=0.38, inside 0.38+0.06=0.44) at Head height (1.52 m).
    // Plus miss check at offset 0.46 m (> 0.44 m).
    {
        let world = server.dim_world();
        spawn_f1_frag(
            world,
            910_001,
            GlamDVec3::new(-40.0 + 0.46, ground_y + 1.52, 32.0),
            GlamDVec3::NEG_Z,
        );
    }
    server.ticks_all(2);
    let med_after_miss = server
        .dim_world()
        .get::<PlayerMedical>(target_ent)
        .unwrap()
        .0
        .clone();
    assert!(
        (med_after_miss.total_hp() - PlayerMedicalState::new().total_hp()).abs() < 1e-4,
        "fragment at lateral offset 0.46 m (> 0.38 + 0.06 = 0.44 m) must miss player capsule"
    );

    {
        let world = server.dim_world();
        spawn_f1_frag(
            world,
            910_002,
            GlamDVec3::new(-40.0 + 0.41, ground_y + 1.48, 32.0),
            GlamDVec3::NEG_Z,
        );
    }
    server.ticks_all(2);
    let med_head = server
        .dim_world()
        .get::<PlayerMedical>(target_ent)
        .unwrap()
        .0
        .clone();
    assert!(
        med_head.zone(BodyZone::Head).hp < med_head.zone(BodyZone::Head).max_hp,
        "grazing 0.060 m capsule fragment at y+1.48 must hit BodyZone::Head: {med_head:?}"
    );
    assert!(
        (med_head.zone(BodyZone::Thorax).hp - med_head.zone(BodyZone::Thorax).max_hp).abs() < 1e-4,
        "headshot fragment must NOT damage Thorax directly when Head survives"
    );

    // Case 2b: Thorax height hit (y + 1.18 m) at 12 m.
    *server
        .dim_world()
        .get_mut::<PlayerMedical>(target_ent)
        .unwrap() = PlayerMedical::default();
    {
        let world = server.dim_world();
        spawn_f1_frag(
            world,
            910_003,
            GlamDVec3::new(-40.0, ground_y + 1.18, 32.0),
            GlamDVec3::NEG_Z,
        );
    }
    server.ticks_all(2);
    let med_thorax = server
        .dim_world()
        .get::<PlayerMedical>(target_ent)
        .unwrap()
        .0
        .clone();
    assert!(
        med_thorax.zone(BodyZone::Thorax).hp < med_thorax.zone(BodyZone::Thorax).max_hp,
        "fragment at y+1.18 must hit BodyZone::Thorax: {med_thorax:?}"
    );

    // Case 2c: Legs height hit (y + 0.35 m) at 12 m.
    *server
        .dim_world()
        .get_mut::<PlayerMedical>(target_ent)
        .unwrap() = PlayerMedical::default();
    {
        let world = server.dim_world();
        spawn_f1_frag(
            world,
            910_004,
            GlamDVec3::new(-40.0 + 0.12, ground_y + 0.35, 32.0),
            GlamDVec3::NEG_Z,
        );
    }
    server.ticks_all(2);
    let med_legs = server
        .dim_world()
        .get::<PlayerMedical>(target_ent)
        .unwrap()
        .0
        .clone();
    let leg_damaged = med_legs.zone(BodyZone::LeftLeg).hp < med_legs.zone(BodyZone::LeftLeg).max_hp
        || med_legs.zone(BodyZone::RightLeg).hp < med_legs.zone(BodyZone::RightLeg).max_hp;
    assert!(
        leg_damaged,
        "fragment at y+0.35 must hit LeftLeg or RightLeg: {med_legs:?}"
    );

    // Case 2d: NPC zone multiplier check: identical 12 m F-1 fragment hits Head (2.0x) vs Legs (0.75x).
    {
        let world = server.dim_world();
        spawn_f1_frag(
            world,
            910_005,
            GlamDVec3::new(-40.0, ground_y + 1.56, -8.0),
            GlamDVec3::NEG_Z,
        );
        spawn_f1_frag(
            world,
            910_006,
            GlamDVec3::new(-46.0 + 0.12, ground_y + 0.35, -8.0),
            GlamDVec3::NEG_Z,
        );
    }
    server.ticks_all(2);
    let head_npc = server.npc_clone(npc_head_id);
    let legs_npc = server.npc_clone(npc_legs_id);
    let head_dmg = 440.0 - head_npc.medical.total_hp();
    let legs_dmg = 440.0 - legs_npc.medical.total_hp();
    assert!(
        head_dmg > legs_dmg * 1.8 && legs_dmg > 10.0,
        "NPC fragment BodyZone multiplier must deal ~2.67x more damage on Head ({head_dmg:.1}) than Legs ({legs_dmg:.1})"
    );
}

#[test]
fn shahed_explosion_digs_deep_crater_spawns_fuel_fires_and_splashes_tank_without_killing_enclosed_crew()
 {
    let mut server = TestServer::start();

    // Build a deep soil pad centered at (-36, -53, -36) with 9 blocks of dirt/grass above bedrock (y = -64),
    // so max_crater_depth = 5 can excavate >= 4 blocks deep without hitting the bedrock cushion.
    for x in -50..=-22 {
        for z in -50..=-22 {
            for y in -61..=-55 {
                server.set_block(x, y, z, "minecraft:dirt");
            }
            server.set_block(x, -54, z, "minecraft:grass_block");
        }
    }
    server.ticks_all(2);

    let pad_surface_y = -53.0_f64;
    let tank_id = server.spawn_vehicle(
        "m1a2_sepv3_abrams",
        GlamDVec3::new(-29.0, pad_surface_y, -36.0), // 7.0 m from blast center (-36, -53, -36)
        0.0,
        TEAM_FRIENDLY,
    );
    let crew_sess = server.join_player_facing(
        VICTIM_B_UUID,
        "TankCrew",
        DVec3::new(-26.2, pad_surface_y, -36.0),
        90.0,
        0.0,
    );
    let crew_ent = server.player_entity(crew_sess);
    server.enter_vehicle(crew_sess, tank_id, "driver_main");
    let baseline_med = PlayerMedicalState::new();
    let initial_optics_hp: f32 = server
        .vehicle_clone(tank_id)
        .damage
        .modules
        .iter()
        .filter(|m| m.kind == sector0_data::armor::ModuleKind::Optics)
        .map(|m| m.hp)
        .sum();
    let initial_track_hp: f32 = server
        .vehicle_clone(tank_id)
        .damage
        .modules
        .iter()
        .filter(|m| m.id.contains("track"))
        .map(|m| m.hp)
        .sum();

    server.dim_world().write_message(ExplosionRequest {
        center: GlamDVec3::new(-36.0, pad_surface_y, -36.0),
        in_dir: GlamVec3::NEG_Y,
        seed: 4242,
        blast_power: 14.5,
        blast_radius_m: 13.0,
        max_crater_depth: 5,
        exclude_player: None,
        tnt_eq_kg_override: Some(45.0),
        blast_source_kind: BLAST_SOURCE_SHAHED_DETONATION,
        overpressure_plate_max_mm: 65.0,
        overpressure_reach_m: 2.4,
        spawn_fuel_fire_count: 5,
        max_crater_depth_override: Some(5),
        smoke_tnt_kg: None,
    });

    let pkts = server.ticks_all(2);
    let msgs = decode_sector0_packets(&pkts);

    // 1) Crater depth strictly > 3 blocks (check y = -54, -55, -56, -57 are all AIR at (-36, y, -36)).
    let mut excavated_depth = 0_i32;
    for dy in 1..=6 {
        if server.block_at(-36, -53 - dy, -36) == BlockStateId::AIR {
            excavated_depth += 1;
        } else {
            break;
        }
    }
    assert!(
        excavated_depth > 3,
        "Shahed blast_power=14.5 max_crater_depth=5 must dig crater deeper than 3 blocks, dug {excavated_depth}"
    );

    // 2) Honest BlastWaveEventMsg with tnt_eq_kg = 45.0 and BLAST_SOURCE_SHAHED_DETONATION.
    let shahed_wave = msgs
        .iter()
        .find_map(|m| match m {
            ServerMessage::BlastWaveEvent(b) if b.source_kind == BLAST_SOURCE_SHAHED_DETONATION => {
                Some(*b)
            }
            _ => None,
        })
        .expect("Shahed explosion must broadcast BLAST_SOURCE_SHAHED_DETONATION BlastWaveEvent");
    assert!((shahed_wave.tnt_eq_kg - 45.0).abs() < 1e-3);

    // 3) 4..=7 FuelFirePatches spawned & synced via 0x1F FuelFirePatchSync.
    let patches: Vec<FuelFirePatch> = server
        .dim_world()
        .resource::<ActiveFuelFirePatches>()
        .patches
        .clone();
    assert!(
        (4..=7).contains(&patches.len()),
        "Shahed explosion must spawn 4..=7 FuelFirePatches, got {}",
        patches.len()
    );
    let create_sync = msgs
        .iter()
        .find_map(|m| match m {
            ServerMessage::FuelFirePatchSync(s) => Some(s.clone()),
            _ => None,
        })
        .expect("FuelFirePatchSync (0x1F) must broadcast when fuel fires spawn");
    assert_eq!(create_sync.patches.len(), patches.len());

    // 4) Tank at 7 m received exterior splash via resolve_vehicle_blast_splash_with_los WITHOUT killing enclosed crew!
    let tank_after = server.vehicle_clone(tank_id);
    assert!(
        !tank_after.damage.knocked_out,
        "Abrams at 7 m must NOT be knocked out by external Shahed blast splash"
    );
    let after_optics_hp: f32 = tank_after
        .damage
        .modules
        .iter()
        .filter(|m| m.kind == sector0_data::armor::ModuleKind::Optics)
        .map(|m| m.hp)
        .sum();
    let after_track_hp: f32 = tank_after
        .damage
        .modules
        .iter()
        .filter(|m| m.id.contains("track"))
        .map(|m| m.hp)
        .sum();
    assert!(
        after_optics_hp < initial_optics_hp || after_track_hp < initial_track_hp,
        "Shahed splash at 7 m must damage tank exterior modules (optics {initial_optics_hp}->{after_optics_hp}, tracks {initial_track_hp}->{after_track_hp})"
    );
    let crew_med = server
        .dim_world()
        .get::<PlayerMedical>(crew_ent)
        .unwrap()
        .0
        .clone();
    assert_eq!(crew_med.life_state, LifeState::Alive);
    assert!(
        (crew_med.total_hp() - baseline_med.total_hp()).abs() < 1e-4,
        "enclosed tank crew (is_enclosed=true) must take ZERO damage from 7m Shahed splash: {crew_med:?}"
    );

    // 5) FuelFirePatch ticks 14 DPS DoT on exposed NPC standing inside patch, and expires with FuelFirePatchSync.
    let fire_npc_id = server.spawn_npc(patches[0].pos, 0.0);
    server.ticks_all(20); // 1.0 s -> ~14 DPS
    let fire_npc_after = server.npc_clone(fire_npc_id);
    let fire_dmg = 440.0 - fire_npc_after.medical.total_hp();
    assert!(
        (12.5..=17.0).contains(&fire_dmg),
        "FuelFirePatch must deal ~14 DPS over 1.0 s (expected ~14 dmg / ~426 total_hp, got total_hp={})",
        fire_npc_after.medical.total_hp()
    );

    // Enclosed tank crew still untouched by nearby FuelFirePatches.
    let crew_med_after_fire = server
        .dim_world()
        .get::<PlayerMedical>(crew_ent)
        .unwrap()
        .0
        .clone();
    assert!(
        (crew_med_after_fire.total_hp() - baseline_med.total_hp()).abs() < 1e-4,
        "enclosed vehicle crew must NOT take FuelFirePatch DoT"
    );

    // Wait out remaining 12 s patch duration -> patches expire and broadcast empty FuelFirePatchSync.
    let expire_pkts = server.ticks_all(240);
    let expire_msgs = decode_sector0_packets(&expire_pkts);
    assert!(
        server
            .dim_world()
            .resource::<ActiveFuelFirePatches>()
            .patches
            .is_empty(),
        "FuelFirePatches must expire after 12 s duration"
    );
    let cleared_sync = expire_msgs.iter().rev().find_map(|m| match m {
        ServerMessage::FuelFirePatchSync(s) if s.patches.is_empty() => Some(s.clone()),
        _ => None,
    });
    assert!(
        cleared_sync.is_some(),
        "expiring all FuelFirePatches must broadcast FuelFirePatchSync with empty patches"
    );
}

#[test]
fn vog17_small_charge_preserves_honest_tnt_eq_and_leaves_no_deep_crater() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let _observer = server.join_player_facing(
        VICTIM_C_UUID,
        "Observer",
        DVec3::new(30.0, ground_y, 35.0),
        0.0,
        0.0,
    );

    // Record ground block directly beneath VOG-17 burst at (30, GROUND_SURFACE_Y, 30).
    let surf_before = server.block_at(30, GROUND_SURFACE_Y - 1, 30);
    let sub_before = server.block_at(30, GROUND_SURFACE_Y - 2, 30);
    assert_ne!(surf_before, BlockStateId::AIR);
    assert_ne!(sub_before, BlockStateId::AIR);

    server.dim_world().write_message(ExplosionRequest {
        center: GlamDVec3::new(30.0, ground_y, 30.0),
        in_dir: GlamVec3::NEG_Y,
        seed: 777,
        blast_power: 1.9,
        blast_radius_m: 2.5,
        max_crater_depth: 0,
        exclude_player: None,
        tnt_eq_kg_override: Some(0.020),
        blast_source_kind: BLAST_SOURCE_GRENADE_BLAST,
        overpressure_plate_max_mm: 0.0,
        overpressure_reach_m: 0.0,
        spawn_fuel_fire_count: 0,
        max_crater_depth_override: Some(0),
        smoke_tnt_kg: None,
    });

    let pkts = server.ticks_all(2);
    let msgs = decode_sector0_packets(&pkts);

    let blast = msgs
        .iter()
        .find_map(|m| match m {
            ServerMessage::BlastWaveEvent(b) if b.source_kind == BLAST_SOURCE_GRENADE_BLAST => {
                Some(*b)
            }
            _ => None,
        })
        .expect("VOG-17 must broadcast BLAST_SOURCE_GRENADE_BLAST BlastWaveEvent");

    assert!(
        (blast.tnt_eq_kg - 0.020).abs() < 1e-5,
        "VOG-17 BlastWaveEvent must report honest tnt_eq_kg = 0.020 (must NOT clamp up to 0.25!), got {}",
        blast.tnt_eq_kg
    );
    assert_ne!(
        server.block_at(30, GROUND_SURFACE_Y - 1, 30),
        BlockStateId::AIR,
        "VOG-17 with max_crater_depth=0 must NOT excavate ground surface crater"
    );
    assert_ne!(
        server.block_at(30, GROUND_SURFACE_Y - 2, 30),
        BlockStateId::AIR,
        "VOG-17 must NOT dig deep crater"
    );
    assert!(
        server
            .dim_world()
            .resource::<ActiveFuelFirePatches>()
            .patches
            .is_empty(),
        "VOG-17 must spawn 0 fuel fire patches"
    );
}

#[test]
fn fragments_ricochet_safely_off_enclosed_mbt_armor_via_fragment_hit_params() {
    use sector0_protocol::messages::ImpactKind;

    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let tank_id = server.spawn_vehicle(
        "m1a2_sepv3_abrams",
        GlamDVec3::new(-30.0, ground_y, 20.0),
        0.0,
        TEAM_FRIENDLY,
    );
    let crew_sess = server.join_player_facing(
        OPERATOR_UUID,
        "ArmorCrew",
        DVec3::new(-27.2, ground_y, 20.0),
        90.0,
        0.0,
    );
    let crew_ent = server.player_entity(crew_sess);
    server.enter_vehicle(crew_sess, tank_id, "driver_main");
    let baseline = PlayerMedicalState::new();

    // Detonate M67 spherical burst 2.5 m ahead of Abrams glacis/turret -> fragments strike MBT armor.
    server
        .dim_world()
        .resource_mut::<PendingFragmentBursts>()
        .0
        .push(CustomFragmentBurst {
            origin: GlamDVec3::new(-30.0, ground_y + 1.5, 16.0),
            normal: GlamVec3::Y,
            spherical: true,
            profile: m67_fragment_profile(),
            owner_entity: None,
            team_id: TEAM_FRIENDLY,
        });

    let pkts = server.ticks_all(3);
    let msgs = decode_sector0_packets(&pkts);
    let saw_ricochet = msgs.iter().any(|m| {
        matches!(
            m,
            ServerMessage::ProjectileImpact(imp)
                if imp.hit_vehicle_id == Some(tank_id)
                    && matches!(imp.kind, ImpactKind::Ricochet | ImpactKind::NonPenetration)
        )
    });
    assert!(
        saw_ricochet,
        "M67 fragments hitting Abrams armor must emit Ricochet/NonPenetration ProjectileImpact"
    );
    assert!(
        !server.vehicle_clone(tank_id).damage.knocked_out,
        "M67 fragments (5-7 mm RHA) must never knock out Abrams"
    );
    let crew_med = server
        .dim_world()
        .get::<PlayerMedical>(crew_ent)
        .unwrap()
        .0
        .clone();
    assert!(
        (crew_med.total_hp() - baseline.total_hp()).abs() < 1e-4,
        "enclosed crew must take 0 damage from fragment hits on MBT armor"
    );
}

#[test]
fn bm21_grad_sub_breach_blast_spares_enclosed_cab_crew_even_when_exposed_gunner_knocks_out_vehicle()
{
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);

    let grad_id = server.spawn_vehicle(
        "bm21_grad",
        GlamDVec3::new(0.0, ground_y, 0.0),
        0.0,
        TEAM_FRIENDLY,
    );
    let driver_sess = server.join_player_facing(
        VICTIM_A_UUID,
        "EnclosedDriver",
        DVec3::new(2.8, ground_y, -1.2),
        90.0,
        0.0,
    );
    let driver_ent = server.player_entity(driver_sess);
    server.enter_vehicle(driver_sess, grad_id, "driver_main");

    let gunner_sess = server.join_player_facing(
        VICTIM_B_UUID,
        "ExposedGunner",
        DVec3::new(2.8, ground_y, 1.7),
        90.0,
        0.0,
    );
    let gunner_ent = server.player_entity(gunner_sess);
    server.enter_vehicle(gunner_sess, grad_id, "gunner_override");

    // Pre-wound exposed gunner player + vehicle crew so sub-breach blast kills exposed gunner and
    // triggers knocked_out_now (2 -> 1 surviving crew) while keeping overpressure < 110 kPa.
    {
        let world = server.dim_world();
        let mut gunner_med = world.get_mut::<PlayerMedical>(gunner_ent).unwrap();
        gunner_med.0.zone_mut(BodyZone::Thorax).hp = 20.0;
        let grad_entity = *world.resource::<VehicleIndex>().0.get(&grad_id).unwrap();
        let mut grad = world.get_mut::<Vehicle>(grad_entity).unwrap();
        for m in &mut grad.damage.modules {
            if m.id == "commander" {
                m.hp = 0.0;
                m.destroyed = true;
            } else if m.id == "gunner" {
                m.hp = 40.0;
            }
        }
        assert_eq!(grad.damage.surviving_crew_count(), 2);
        assert!(!grad.damage.knocked_out);
    }

    // gunner_override eye_pos.x (+13.5u) maps to -0.844m world X (geo +X mirrors to -X);
    // blast at x=-7.0m sits ~6.16m from exposed gunner (seat_p ~84 kPa -> open_dmg ~55)
    // and >= 5.90m from hull/wheels (< 110 kPa, strictly sub-breach).
    server.dim_world().write_message(ExplosionRequest {
        center: GlamDVec3::new(-7.0, ground_y + 2.24, 1.675),
        in_dir: GlamVec3::X,
        seed: 5150,
        blast_power: 4.0,
        blast_radius_m: 9.0,
        max_crater_depth: 1,
        exclude_player: None,
        tnt_eq_kg_override: Some(5.0),
        blast_source_kind: BLAST_SOURCE_GRENADE_BLAST,
        overpressure_plate_max_mm: 0.0,
        overpressure_reach_m: 0.0,
        spawn_fuel_fire_count: 0,
        max_crater_depth_override: Some(1),
        smoke_tnt_kg: None,
    });

    server.ticks_all(2);

    let grad_after = server.vehicle_clone(grad_id);
    assert!(
        grad_after.damage.knocked_out,
        "destroying exposed gunner with commander down must flip bm21_grad knocked_out = true"
    );

    let gunner_med = server
        .dim_world()
        .get::<PlayerMedical>(gunner_ent)
        .unwrap()
        .0
        .clone();
    assert!(
        matches!(
            gunner_med.life_state,
            LifeState::Downed { .. } | LifeState::Dead
        ),
        "exposed gunner_override occupant must be downed or killed by sub-breach blast wave, got {:?}",
        gunner_med.life_state
    );
    assert!(
        gunner_med.zone(BodyZone::Thorax).hp <= 0.0,
        "exposed gunner_override Thorax must be depleted by sub-breach blast wave: {:?}",
        gunner_med.zone(BodyZone::Thorax)
    );

    let baseline = PlayerMedicalState::new();
    let driver_med = server
        .dim_world()
        .get::<PlayerMedical>(driver_ent)
        .unwrap()
        .0
        .clone();
    assert_eq!(
        driver_med.life_state,
        LifeState::Alive,
        "enclosed cab crew (is_enclosed=true) must survive sub-breach blast even when knocked_out_now fires"
    );
    assert!(
        (driver_med.total_hp() - baseline.total_hp()).abs() < 1e-4,
        "enclosed driver_main crew must take ZERO damage from sub-breach blast: {driver_med:?}"
    );
}
