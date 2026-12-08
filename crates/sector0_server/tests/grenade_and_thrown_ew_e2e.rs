#![recursion_limit = "256"]

use std::path::PathBuf;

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
use mcrs_minecraft_engine_item::{ItemPlugin, SlotRef, Slots};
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
use mcrs_minecraft_item_component::{Count, CustomData};
use mcrs_minecraft_item_table::ItemTable;
use mcrs_minecraft_network::metrics::PacketDispatcher;
use mcrs_minecraft_network::{ConnectionState, Instant};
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
use sector0_medical::{BodyZone, DamageCause, LifeState, PlayerMedicalState};
use sector0_protocol::messages::{
    BLAST_SOURCE_GRENADE_BLAST, ClientMessage, EXT_FLAG_EW_JAMMER_MOUNTED, EwJammerMountActionMsg,
    EwJammerRadioSyncMsg, GrenadeEventMsg, SeatActionKind, SeatActionMsg, ServerMessage,
    ThrowGrenadeMsg, UavEquipmentActionMsg, VehicleStateMsg,
};
use sector0_protocol::{decode_server, encode_client};
use sector0_radio::PlacementMode;
use sector0_server::Sector0ServerPlugin;
use sector0_server::ballistics_plugin::ActiveProjectiles;
use sector0_server::equipment_items::{
    EquipmentRequestSource, HEAD_ARMOR_SLOT, ITEM_ID_EW_JAMMER_DOME, ITEM_ID_F1_FRAG_GRENADE,
    ITEM_ID_FIBER_SPOOL_MODULE, ITEM_ID_FPV_CONTROLLER, ITEM_ID_FPV_GOGGLES, ITEM_ID_FPV_QUAD_10,
    ITEM_ID_HEDP_DROP_MUN, ITEM_ID_LANCET_3_CATAPULT, ITEM_ID_M67_FRAG_GRENADE, ITEM_ID_MAVIC_3T,
    ITEM_ID_MAVIC_RC, ITEM_ID_OG7V_WARHEAD, ITEM_ID_PG7VL_WARHEAD, ITEM_ID_RQ20_PUMA,
    ITEM_ID_SHAHED_LAUNCHER_RAIL, ITEM_ID_TACTICAL_RADIO, ITEM_ID_UAV_BATTERY, ITEM_ID_UAV_TABLET,
    ITEM_ID_VOG_17_DROP, OFFHAND_SLOT, build_equipment_stack_for_table_with_count,
    consume_equipment_item, give_equipment_item_with_count, place_equipment_in_slot,
    player_count_item_anywhere, player_has_item_anywhere,
};
use sector0_server::ew_jammer_plugin::ActiveThrownEwJammers;
use sector0_server::grenade_plugin::{
    ActiveGrenades, GRENADE_ACTION_CANCEL_PIN, GRENADE_ACTION_START_COOK,
    GRENADE_ACTION_START_PIN_PULL, GRENADE_ACTION_THROW_HIGH, GRENADE_ACTION_THROW_UNDERHAND,
    GRENADE_EVENT_BOUNCE, GRENADE_EVENT_DETONATE, GRENADE_EVENT_PIN_CANCELLED,
    GRENADE_EVENT_PIN_PULLED, GRENADE_EVENT_SPAWN_THROWN, GRENADE_EVENT_SPOON_POPPED,
    PlayerGrenadeHands,
};
use sector0_server::intel_plugin::TEAM_FRIENDLY;
use sector0_server::medical_plugin::{PlayerMedical, PlayerMedicalDamageEvent};
use sector0_server::npc_plugin::{RagdollNpc, spawn_ragdoll_npc};
use sector0_server::proving_ground::GROUND_SURFACE_Y;
use sector0_server::vehicle_plugin::{
    NextIds, Vehicle, VehicleCatalog, VehicleIndex, spawn_vehicle_with_team,
};

const OPERATOR_UUID: Uuid = Uuid::from_u128(0x000E_5001_0001);
const SECOND_UUID: Uuid = Uuid::from_u128(0x000E_5001_0002);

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
            uuid: OPERATOR_UUID,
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

    fn give_item_count(
        &mut self,
        player: Entity,
        item_id: &str,
        count: u8,
        slot: Option<u8>,
        allow_duplicate: bool,
    ) -> bool {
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
                        allow_duplicate,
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
            .expect("give_equipment_item_with_count system runs");
        self.ticks_all(1);
        ok
    }

    fn consume_item(
        &mut self,
        player: Entity,
        item_id: &str,
        count: u8,
        preferred: Option<u16>,
    ) -> bool {
        let item_id = item_id.to_owned();
        let world = self.dim_world();
        let ok = world
            .run_system_once(
                move |mut commands: bevy_ecs::prelude::Commands,
                      players: bevy_ecs::prelude::Query<&Slots>,
                      custom_data: bevy_ecs::prelude::Query<&CustomData>,
                      counts: bevy_ecs::prelude::Query<&Count>| {
                    let Ok(slots) = players.get(player) else {
                        return false;
                    };
                    consume_equipment_item(
                        player,
                        &item_id,
                        count,
                        preferred,
                        slots,
                        &custom_data,
                        &counts,
                        &mut commands,
                    )
                },
            )
            .expect("consume_equipment_item runs");
        self.ticks_all(1);
        ok
    }

    fn place_in_slot(&mut self, player: Entity, item_id: &str, slot: u16) -> bool {
        let item_id = item_id.to_owned();
        let world = self.dim_world();
        let ok = world
            .run_system_once(
                move |mut commands: bevy_ecs::prelude::Commands,
                      players: bevy_ecs::prelude::Query<Option<&PlayerGameMode>>,
                      table: Option<bevy_ecs::prelude::Res<ItemTable>>,
                      vanilla_req: Option<bevy_ecs::prelude::Res<VanillaInventoryRequests>>,
                      eq_src: Option<bevy_ecs::prelude::Res<EquipmentRequestSource>>| {
                    let gm = players.get(player).ok().flatten();
                    place_equipment_in_slot(
                        player,
                        &item_id,
                        slot,
                        gm,
                        table.as_deref(),
                        vanilla_req.is_some(),
                        eq_src.map(|s| s.0),
                        &mut commands,
                    )
                },
            )
            .expect("place_equipment_in_slot runs");
        self.ticks_all(1);
        ok
    }

    fn select_slot(&mut self, player: Entity, slot: u8) {
        let world = self.dim_world();
        world.commands().entity(player).select_slot(slot);
        world.flush();
        self.ticks_all(1);
    }

    fn has_item_anywhere(&mut self, player: Entity, item_id: &str) -> bool {
        let item_id = item_id.to_owned();
        let world = self.dim_world();
        world
            .run_system_once(
                move |players: bevy_ecs::prelude::Query<&Slots>,
                      custom_data: bevy_ecs::prelude::Query<&CustomData>| {
                    let Ok(slots) = players.get(player) else {
                        return false;
                    };
                    player_has_item_anywhere(slots, &custom_data, &item_id)
                },
            )
            .expect("player_has_item_anywhere runs")
    }

    fn count_item_anywhere(&mut self, player: Entity, item_id: &str) -> u32 {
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

    fn force_creative_slot(&mut self, player: Entity, item_id: Option<&str>, slot: u16) {
        let item_owned = item_id.map(str::to_owned);
        let prev_mode = self
            .dim_world()
            .get::<PlayerGameMode>(player)
            .map(|gm| gm.0)
            .unwrap_or(GameMode::Survival);
        self.dim_world()
            .get_mut::<PlayerGameMode>(player)
            .unwrap()
            .0 = GameMode::Creative;
        let world = self.dim_world();
        world
            .run_system_once(
                move |mut commands: bevy_ecs::prelude::Commands,
                      table: Option<bevy_ecs::prelude::Res<ItemTable>>| {
                    let slot_ref = SlotRef {
                        holder: player,
                        index: slot,
                    };
                    match item_owned.as_deref() {
                        Some(id) => {
                            let table = table.expect("ItemTable present");
                            let stack = build_equipment_stack_for_table_with_count(id, 1, &table);
                            commands.entity(player).creative_set(slot_ref, Some(stack));
                        }
                        None => {
                            commands.entity(player).creative_set(slot_ref, None);
                        }
                    }
                },
            )
            .expect("creative_set runs");
        self.ticks_all(1);
        self.dim_world()
            .get_mut::<PlayerGameMode>(player)
            .unwrap()
            .0 = prev_mode;
        self.ticks_all(1);
    }
}

fn decode_sector0_packets(packets: &[OutboundPlayerPacket]) -> Vec<ServerMessage> {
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

fn grenade_events(packets: &[OutboundPlayerPacket]) -> Vec<GrenadeEventMsg> {
    decode_sector0_packets(packets)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::GrenadeEvent(g) => Some(g),
            _ => None,
        })
        .collect()
}

fn latest_ew_sync(packets: &[OutboundPlayerPacket]) -> Option<EwJammerRadioSyncMsg> {
    decode_sector0_packets(packets)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::EwJammerRadioSync(sync) => Some(sync),
            _ => None,
        })
        .next_back()
}

fn latest_vehicle_state(
    packets: &[OutboundPlayerPacket],
    vehicle_id: u32,
) -> Option<VehicleStateMsg> {
    decode_sector0_packets(packets)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::VehicleState(vs) if vs.vehicle_id == vehicle_id => Some(vs),
            _ => None,
        })
        .next_back()
}

#[test]
fn equipment_items_all_ids_counts_consumption_head_slot_and_s0_uav_give() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_anchor, session) = server.join_player_facing(
        OPERATOR_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 12.0),
        180.0,
        0.0,
    );
    let player = server.player_entity(session);

    let all_new_ids = [
        ITEM_ID_UAV_TABLET,
        ITEM_ID_FPV_CONTROLLER,
        ITEM_ID_FPV_GOGGLES,
        ITEM_ID_MAVIC_RC,
        ITEM_ID_M67_FRAG_GRENADE,
        ITEM_ID_F1_FRAG_GRENADE,
        ITEM_ID_RQ20_PUMA,
        ITEM_ID_FPV_QUAD_10,
        ITEM_ID_MAVIC_3T,
        ITEM_ID_SHAHED_LAUNCHER_RAIL,
        ITEM_ID_LANCET_3_CATAPULT,
        ITEM_ID_PG7VL_WARHEAD,
        ITEM_ID_OG7V_WARHEAD,
        ITEM_ID_FIBER_SPOOL_MODULE,
        ITEM_ID_VOG_17_DROP,
        ITEM_ID_HEDP_DROP_MUN,
        ITEM_ID_UAV_BATTERY,
    ];
    assert_eq!(all_new_ids.len(), 17);
    assert_eq!(ITEM_ID_TACTICAL_RADIO, "tactical_radio");
    assert_eq!(ITEM_ID_EW_JAMMER_DOME, "ew_jammer_dome");

    // 1) `/s0 uav give m67_frag_grenade 4` gives stack of 4; consuming 1 leaves 3.
    server.send_command(session, "s0 uav give m67_frag_grenade 4");
    server.ticks_all(1);
    assert!(server.has_item_anywhere(player, ITEM_ID_M67_FRAG_GRENADE));
    assert_eq!(
        server.count_item_anywhere(player, ITEM_ID_M67_FRAG_GRENADE),
        4
    );
    assert!(server.consume_item(player, ITEM_ID_M67_FRAG_GRENADE, 1, None));
    assert_eq!(
        server.count_item_anywhere(player, ITEM_ID_M67_FRAG_GRENADE),
        3
    );

    // 2) Grant fpv_goggles directly into HEAD_ARMOR_SLOT (39) and og7v_warhead into OFFHAND_SLOT (40).
    assert!(server.place_in_slot(player, ITEM_ID_FPV_GOGGLES, HEAD_ARMOR_SLOT as u16));
    assert!(server.has_item_anywhere(player, ITEM_ID_FPV_GOGGLES));
    assert!(server.place_in_slot(player, ITEM_ID_OG7V_WARHEAD, OFFHAND_SLOT as u16));
    assert!(server.has_item_anywhere(player, ITEM_ID_OG7V_WARHEAD));

    // 3) Grant remaining UAV / module items via give_equipment_item_with_count & `/s0 uav give`.
    server.send_command(session, "s0 uav give uav_battery 3");
    server.ticks_all(1);
    assert_eq!(server.count_item_anywhere(player, ITEM_ID_UAV_BATTERY), 3);
    assert!(server.give_item_count(player, ITEM_ID_FIBER_SPOOL_MODULE, 2, None, true));
    assert_eq!(
        server.count_item_anywhere(player, ITEM_ID_FIBER_SPOOL_MODULE),
        2
    );
}

#[test]
fn armor_slot_filtering_only_counts_fpv_goggles_in_head_slot_39() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_anchor, session) = server.join_player_facing(
        OPERATOR_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 12.0),
        180.0,
        0.0,
    );
    let player = server.player_entity(session);

    // 1) fpv_goggles in HEAD_ARMOR_SLOT (39) -> detected (true, count == 1).
    assert!(server.place_in_slot(player, ITEM_ID_FPV_GOGGLES, HEAD_ARMOR_SLOT as u16));
    assert!(server.has_item_anywhere(player, ITEM_ID_FPV_GOGGLES));
    assert_eq!(server.count_item_anywhere(player, ITEM_ID_FPV_GOGGLES), 1);
    server.force_creative_slot(player, None, HEAD_ARMOR_SLOT as u16);

    // 2) fpv_goggles in wrong armor slot (feet slot 36) -> ignored (false, count == 0, unconsumable).
    server.force_creative_slot(player, Some(ITEM_ID_FPV_GOGGLES), 36);
    assert!(
        server
            .dim_world()
            .get::<Slots>(player)
            .unwrap()
            .get(36)
            .is_some(),
        "test precondition: slot 36 populated"
    );
    assert!(
        !server.has_item_anywhere(player, ITEM_ID_FPV_GOGGLES),
        "fpv_goggles in feet armor slot 36 must return false"
    );
    assert_eq!(server.count_item_anywhere(player, ITEM_ID_FPV_GOGGLES), 0);
    assert!(!server.consume_item(player, ITEM_ID_FPV_GOGGLES, 1, None));
    server.force_creative_slot(player, None, 36);

    // 3) non-goggle item (uav_tablet) in HEAD_ARMOR_SLOT (39) -> ignored (false, count == 0, unconsumable).
    server.force_creative_slot(player, Some(ITEM_ID_UAV_TABLET), HEAD_ARMOR_SLOT as u16);
    assert!(
        server
            .dim_world()
            .get::<Slots>(player)
            .unwrap()
            .get(HEAD_ARMOR_SLOT)
            .is_some(),
        "test precondition: slot 39 populated with uav_tablet"
    );
    assert!(
        !server.has_item_anywhere(player, ITEM_ID_UAV_TABLET),
        "non-goggle uav_tablet in helmet slot 39 must return false"
    );
    assert_eq!(server.count_item_anywhere(player, ITEM_ID_UAV_TABLET), 0);
    assert!(!server.consume_item(player, ITEM_ID_UAV_TABLET, 1, None));
}

#[test]
fn same_tick_split_stack_grenade_throws_consume_both_slots_and_reject_third() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_anchor, session) = server.join_player_facing(
        OPERATOR_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 12.0),
        180.0,
        0.0,
    );
    let player = server.player_entity(session);

    // Split stack: 1 M67 in hotbar slot 1 + 1 M67 in hotbar slot 2.
    assert!(server.place_in_slot(player, ITEM_ID_M67_FRAG_GRENADE, 1));
    assert!(server.place_in_slot(player, ITEM_ID_M67_FRAG_GRENADE, 2));
    server.select_slot(player, 1);
    assert_eq!(
        server.count_item_anywhere(player, ITEM_ID_M67_FRAG_GRENADE),
        2
    );

    let eye = DVec3::new(0.0, ground_y + 1.62, 12.0);
    // Queue 3 full StartPinPull -> ThrowHigh sequences inside a single tick.
    for dir_x in [-0.25_f32, 0.25, 0.0] {
        server.send_sector0(
            session,
            &ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
                grenade_id: ITEM_ID_M67_FRAG_GRENADE.into(),
                action: GRENADE_ACTION_START_PIN_PULL,
                eye_pos: eye.to_array(),
                throw_dir: [dir_x, 0.1, -1.0],
            }),
        );
        server.send_sector0(
            session,
            &ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
                grenade_id: ITEM_ID_M67_FRAG_GRENADE.into(),
                action: GRENADE_ACTION_THROW_HIGH,
                eye_pos: eye.to_array(),
                throw_dir: [dir_x, 0.1, -1.0],
            }),
        );
    }

    let pkts = server.ticks_all(1);
    let spawn_count = grenade_events(&pkts)
        .into_iter()
        .filter(|e| e.event_kind == GRENADE_EVENT_SPAWN_THROWN)
        .count();
    assert_eq!(
        spawn_count, 2,
        "only 2 grenades existed across slots 1 and 2; 3rd same-tick throw must be rejected"
    );
    assert_eq!(server.dim_world().resource::<ActiveGrenades>().0.len(), 2);
    assert_eq!(
        server.count_item_anywhere(player, ITEM_ID_M67_FRAG_GRENADE),
        0,
        "BOTH split-stack slots 1 and 2 must be consumed in the same tick"
    );
    let world = server.dim_world();
    let slots = world.get::<Slots>(player).unwrap();
    assert!(slots.get(1).is_none(), "slot 1 must be vacated");
    assert!(slots.get(2).is_none(), "slot 2 must be vacated");
}

#[test]
fn grenade_pin_cancel_cook_bounce_and_fragment_detonation_m67_and_f1() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);

    // Solid stone wall at z = -4, x in -4..=4, y in GROUND_SURFACE_Y..=(GROUND_SURFACE_Y + 4)
    for x in -4..=4 {
        for y in GROUND_SURFACE_Y..=(GROUND_SURFACE_Y + 4) {
            server.set_block(x, y, -4, "minecraft:stone");
        }
    }
    server.ticks_all(1);

    let (_anchor, session) = server.join_player_facing(
        OPERATOR_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 6.0),
        180.0,
        0.0,
    );
    let player = server.player_entity(session);

    // Give 2 M67 and 1 F-1 grenades.
    assert!(server.give_item_count(player, ITEM_ID_M67_FRAG_GRENADE, 2, Some(1), false));
    assert!(server.give_item_count(player, ITEM_ID_F1_FRAG_GRENADE, 1, Some(2), false));
    server.select_slot(player, 1);

    let eye = DVec3::new(0.0, ground_y + 1.62, 6.0);

    // 1) StartPinPull -> CancelPin MUST NOT consume M67 (remains 2).
    server.send_sector0(
        session,
        &ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
            grenade_id: ITEM_ID_M67_FRAG_GRENADE.into(),
            action: GRENADE_ACTION_START_PIN_PULL,
            eye_pos: eye.to_array(),
            throw_dir: [0.0, 0.0, -1.0],
        }),
    );
    let pkts_pull = server.ticks_all(1);
    let evs_pull = grenade_events(&pkts_pull);
    assert!(
        evs_pull
            .iter()
            .any(|e| e.event_kind == GRENADE_EVENT_PIN_PULLED
                && e.grenade_id == ITEM_ID_M67_FRAG_GRENADE),
        "StartPinPull must emit GrenadeEvent::PinPulled"
    );

    server.send_sector0(
        session,
        &ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
            grenade_id: ITEM_ID_M67_FRAG_GRENADE.into(),
            action: GRENADE_ACTION_CANCEL_PIN,
            eye_pos: eye.to_array(),
            throw_dir: [0.0, 0.0, -1.0],
        }),
    );
    let pkts_cancel = server.ticks_all(1);
    let evs_cancel = grenade_events(&pkts_cancel);
    assert!(
        evs_cancel
            .iter()
            .any(|e| e.event_kind == GRENADE_EVENT_PIN_CANCELLED),
        "CancelPin must emit GrenadeEvent::PinCancelled"
    );
    assert_eq!(
        server.count_item_anywhere(player, ITEM_ID_M67_FRAG_GRENADE),
        2,
        "CancelPin must leave M67 count unspent at 2"
    );

    // 2) StartPinPull -> StartCook (1.50 s = 30 ticks) -> ThrowHigh towards stone wall at z = -4.
    server.send_sector0(
        session,
        &ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
            grenade_id: ITEM_ID_M67_FRAG_GRENADE.into(),
            action: GRENADE_ACTION_START_PIN_PULL,
            eye_pos: eye.to_array(),
            throw_dir: [0.0, 0.0, -1.0],
        }),
    );
    server.ticks_all(1);
    server.send_sector0(
        session,
        &ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
            grenade_id: ITEM_ID_M67_FRAG_GRENADE.into(),
            action: GRENADE_ACTION_START_COOK,
            eye_pos: eye.to_array(),
            throw_dir: [0.0, 0.0, -1.0],
        }),
    );
    let pkts_cook = server.ticks_all(30); // 1.50 s elapsed, 2.70 s remaining
    assert!(
        grenade_events(&pkts_cook)
            .iter()
            .any(|e| e.event_kind == GRENADE_EVENT_SPOON_POPPED
                && (e.remaining_fuze_s - 4.20).abs() < 0.05),
        "StartCook must emit GrenadeEvent::SpoonPopped with ~4.20s M67 fuze"
    );

    // Place an exposed NPC near the wall bounce area (0, ground_y, -1.5) to confirm real shrapnel hits.
    let wall_npc_id = server.spawn_npc(GlamDVec3::new(0.0, ground_y, -1.5), 0.0);

    server.send_sector0(
        session,
        &ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
            grenade_id: ITEM_ID_M67_FRAG_GRENADE.into(),
            action: GRENADE_ACTION_THROW_HIGH,
            eye_pos: eye.to_array(),
            throw_dir: [0.0, 0.05, -1.0],
        }),
    );
    let pkts_throw = server.ticks_all(1);
    let evs_throw = grenade_events(&pkts_throw);
    let spawn_ev = evs_throw
        .iter()
        .find(|e| e.event_kind == GRENADE_EVENT_SPAWN_THROWN)
        .expect("ThrowHigh must emit SpawnThrown");
    assert!(
        (spawn_ev.remaining_fuze_s - 2.70).abs() < 0.12,
        "M67 cooked 1.50 s out of 4.20 s must have ~2.70 s remaining, got {}",
        spawn_ev.remaining_fuze_s
    );
    assert_eq!(
        server.count_item_anywhere(player, ITEM_ID_M67_FRAG_GRENADE),
        1,
        "ThrowHigh must consume 1 M67 (2 -> 1)"
    );

    // Step 52 ticks (2.60 s): must bounce off stone wall, must NOT have detonated early!
    let pkts_flight = server.ticks_all(52);
    let evs_flight = grenade_events(&pkts_flight);
    assert!(
        evs_flight
            .iter()
            .any(|e| e.event_kind == GRENADE_EVENT_BOUNCE),
        "M67 thrown at stone wall must emit GrenadeEvent::Bounce"
    );
    assert!(
        !evs_flight
            .iter()
            .any(|e| e.event_kind == GRENADE_EVENT_DETONATE),
        "M67 must NOT detonate before remaining 2.70 s expires"
    );

    // Capture projectile ID baseline just before M67 detonates so we can prove all 55 fragments spawned.
    let proj_before_m67 = server
        .dim_world()
        .resource_mut::<NextIds>()
        .alloc_projectile();
    let mut pkts_det = server.ticks_all(1);
    if !grenade_events(&pkts_det)
        .iter()
        .any(|e| e.event_kind == GRENADE_EVENT_DETONATE)
    {
        pkts_det.extend(server.ticks_all(1));
    }
    let det_ev = grenade_events(&pkts_det)
        .into_iter()
        .find(|e| e.event_kind == GRENADE_EVENT_DETONATE)
        .expect("M67 must detonate right at remaining_fuze_s = 2.70s");
    assert_eq!(det_ev.grenade_id, ITEM_ID_M67_FRAG_GRENADE);

    let proj_after_m67 = server
        .dim_world()
        .resource_mut::<NextIds>()
        .alloc_projectile();
    assert_eq!(
        proj_after_m67 - proj_before_m67 - 1,
        55,
        "M67 detonation must spawn exactly 55 physical fragments"
    );
    assert!(
        decode_sector0_packets(&pkts_det).iter().any(|m| {
            matches!(m, ServerMessage::BlastWaveEvent(b) if b.source_kind == BLAST_SOURCE_GRENADE_BLAST)
        }),
        "M67 detonation must broadcast BLAST_SOURCE_GRENADE_BLAST BlastWaveEvent"
    );
    server.ticks_all(4);
    assert!(
        server.npc_clone(wall_npc_id).medical.total_hp() < 440.0,
        "M67 shrapnel near wall must wound/kill exposed NPC"
    );
    assert!(server.dim_world().resource::<ActiveGrenades>().0.is_empty());

    // 3) F-1 grenade: StartPinPull -> StartCook (1.0 s = 20 ticks, 3.80 s fuse -> 2.80 s rem) -> ThrowUnderhand
    server.select_slot(player, 2);
    server.send_sector0(
        session,
        &ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
            grenade_id: ITEM_ID_F1_FRAG_GRENADE.into(),
            action: GRENADE_ACTION_START_PIN_PULL,
            eye_pos: eye.to_array(),
            throw_dir: [0.0, 0.0, -1.0],
        }),
    );
    server.ticks_all(1);
    server.send_sector0(
        session,
        &ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
            grenade_id: ITEM_ID_F1_FRAG_GRENADE.into(),
            action: GRENADE_ACTION_START_COOK,
            eye_pos: eye.to_array(),
            throw_dir: [0.0, 0.0, -1.0],
        }),
    );
    server.ticks_all(20); // 1.00 s cooked
    server.send_sector0(
        session,
        &ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
            grenade_id: ITEM_ID_F1_FRAG_GRENADE.into(),
            action: GRENADE_ACTION_THROW_UNDERHAND,
            eye_pos: eye.to_array(),
            throw_dir: [0.0, -0.1, -0.995],
        }),
    );
    let pkts_f1_throw = server.ticks_all(1);
    let f1_spawn = grenade_events(&pkts_f1_throw)
        .into_iter()
        .find(|e| {
            e.event_kind == GRENADE_EVENT_SPAWN_THROWN && e.grenade_id == ITEM_ID_F1_FRAG_GRENADE
        })
        .expect("F-1 ThrowUnderhand must emit SpawnThrown");
    assert!((f1_spawn.remaining_fuze_s - 2.80).abs() < 0.12);
    assert_eq!(
        server.count_item_anywhere(player, ITEM_ID_F1_FRAG_GRENADE),
        0
    );

    let proj_before_f1 = server
        .dim_world()
        .resource_mut::<NextIds>()
        .alloc_projectile();
    // Wait remaining 2.80 s (56 ticks) for F-1 detonation + 72 fragments
    let pkts_f1_wait = server.ticks_all(56);
    let proj_after_f1 = server
        .dim_world()
        .resource_mut::<NextIds>()
        .alloc_projectile();
    let f1_evs = grenade_events(&pkts_f1_wait);
    assert!(
        f1_evs.iter().any(|e| e.event_kind == GRENADE_EVENT_BOUNCE),
        "F-1 underhand roll on ground must bounce"
    );
    assert!(
        f1_evs
            .iter()
            .any(|e| e.event_kind == GRENADE_EVENT_DETONATE
                && e.grenade_id == ITEM_ID_F1_FRAG_GRENADE),
        "F-1 must detonate after remaining 2.80s"
    );
    assert!(
        decode_sector0_packets(&pkts_f1_wait).iter().any(|m| {
            matches!(m, ServerMessage::BlastWaveEvent(b) if b.source_kind == BLAST_SOURCE_GRENADE_BLAST)
        }),
        "F-1 detonation must broadcast BLAST_SOURCE_GRENADE_BLAST BlastWaveEvent"
    );
    assert_eq!(
        proj_after_f1 - proj_before_f1 - 1,
        72,
        "F-1 detonation must spawn exactly 72 physical fragments"
    );
    assert!(server.dim_world().resource::<ActiveProjectiles>().0.len() <= 72);
}

#[test]
fn cooked_grenade_drops_on_downed_dead_disconnect_and_overcook_detonates() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);

    let (_anchor_a, sess_a) = server.join_player_facing(
        OPERATOR_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 10.0),
        180.0,
        0.0,
    );
    let player_a = server.player_entity(sess_a);

    // Case A: Player goes Downed while cooking M67 -> immediately drops live grenade and detonates!
    assert!(server.give_item_count(player_a, ITEM_ID_M67_FRAG_GRENADE, 1, Some(1), false));
    server.select_slot(player_a, 1);
    let eye_a = DVec3::new(0.0, ground_y + 1.62, 10.0);
    server.send_sector0(
        sess_a,
        &ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
            grenade_id: ITEM_ID_M67_FRAG_GRENADE.into(),
            action: GRENADE_ACTION_START_PIN_PULL,
            eye_pos: eye_a.to_array(),
            throw_dir: [0.0, 0.0, -1.0],
        }),
    );
    server.ticks_all(1);
    server.send_sector0(
        sess_a,
        &ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
            grenade_id: ITEM_ID_M67_FRAG_GRENADE.into(),
            action: GRENADE_ACTION_START_COOK,
            eye_pos: eye_a.to_array(),
            throw_dir: [0.0, 0.0, -1.0],
        }),
    );
    server.ticks_all(10); // cooked 0.50 s

    let bystander_down_npc = server.spawn_npc(GlamDVec3::new(1.5, ground_y, 10.0), 0.0);
    server
        .dim_world()
        .write_message(PlayerMedicalDamageEvent::simple(
            player_a,
            BodyZone::Thorax,
            85.0,
            DamageCause::Ballistic,
            [0.0; 3],
        ));
    let pkts_down = server.ticks_all(1);
    assert!(matches!(
        server
            .dim_world()
            .get::<PlayerMedical>(player_a)
            .map(|m| m.0.life_state),
        Some(LifeState::Downed { .. })
    ));
    assert!(
        server
            .dim_world()
            .resource::<PlayerGrenadeHands>()
            .0
            .is_empty(),
        "Downed player must no longer hold grenade in hand"
    );
    assert_eq!(
        server.dim_world().resource::<ActiveGrenades>().0.len(),
        1,
        "Downed player cooking grenade MUST immediately spawn live ActiveGrenade on the ground"
    );
    assert!(
        grenade_events(&pkts_down)
            .iter()
            .any(|e| e.event_kind == GRENADE_EVENT_SPAWN_THROWN),
        "Downed drop must emit GrenadeEvent::SpawnThrown"
    );

    let pkts_down_det = server.ticks_all(78);
    assert!(
        grenade_events(&pkts_down_det)
            .iter()
            .any(|e| e.event_kind == GRENADE_EVENT_DETONATE),
        "Dropped cooked grenade after Downed must honestly detonate"
    );
    server.ticks_all(4);
    assert!(
        server.npc_clone(bystander_down_npc).medical.total_hp() < 440.0,
        "Dropped cooked grenade must honestly damage/kill nearby targets"
    );

    // Restore player A and test Case B: Overcook to 0.0 s in hand -> detonates in hand!
    *server
        .dim_world()
        .get_mut::<PlayerMedical>(player_a)
        .unwrap() = PlayerMedical(PlayerMedicalState::new());
    assert!(server.give_item_count(player_a, ITEM_ID_F1_FRAG_GRENADE, 1, Some(1), true));
    server.select_slot(player_a, 1);
    server.send_sector0(
        sess_a,
        &ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
            grenade_id: ITEM_ID_F1_FRAG_GRENADE.into(),
            action: GRENADE_ACTION_START_PIN_PULL,
            eye_pos: eye_a.to_array(),
            throw_dir: [0.0, 0.0, -1.0],
        }),
    );
    server.ticks_all(1);
    server.send_sector0(
        sess_a,
        &ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
            grenade_id: ITEM_ID_F1_FRAG_GRENADE.into(),
            action: GRENADE_ACTION_START_COOK,
            eye_pos: eye_a.to_array(),
            throw_dir: [0.0, 0.0, -1.0],
        }),
    );
    let pkts_overcook = server.ticks_all(78); // >= 3.80 s
    assert!(
        grenade_events(&pkts_overcook)
            .iter()
            .any(|e| e.event_kind == GRENADE_EVENT_DETONATE
                && e.grenade_id == ITEM_ID_F1_FRAG_GRENADE),
        "Overcooking F-1 to 0.0 s must detonate in operator's hand"
    );
    assert_eq!(
        server
            .dim_world()
            .get::<PlayerMedical>(player_a)
            .unwrap()
            .0
            .life_state,
        LifeState::Dead,
        "Overcooked F-1 in hand must kill the operator"
    );

    // Case C: Player B disconnects while cooking M67 -> drops live grenade at last pos and detonates!
    let (_anchor_b, sess_b) = server.join_player_facing(
        SECOND_UUID,
        "Disconnecter",
        DVec3::new(10.0, ground_y, 10.0),
        180.0,
        0.0,
    );
    let player_b = server.player_entity(sess_b);
    let disc_npc = server.spawn_npc(GlamDVec3::new(11.5, ground_y, 10.0), 0.0);
    assert!(server.give_item_count(player_b, ITEM_ID_M67_FRAG_GRENADE, 1, Some(1), false));
    server.select_slot(player_b, 1);
    let eye_b = DVec3::new(10.0, ground_y + 1.62, 10.0);
    server.send_sector0(
        sess_b,
        &ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
            grenade_id: ITEM_ID_M67_FRAG_GRENADE.into(),
            action: GRENADE_ACTION_START_PIN_PULL,
            eye_pos: eye_b.to_array(),
            throw_dir: [0.0, 0.0, -1.0],
        }),
    );
    server.ticks_all(1);
    server.send_sector0(
        sess_b,
        &ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
            grenade_id: ITEM_ID_M67_FRAG_GRENADE.into(),
            action: GRENADE_ACTION_START_COOK,
            eye_pos: eye_b.to_array(),
            throw_dir: [0.0, 0.0, -1.0],
        }),
    );
    server.ticks_all(10);

    // Despawn player B (simulate disconnect)
    server.dim_world().despawn(player_b);
    let pkts_disc = server.ticks_all(1);
    assert_eq!(
        server.dim_world().resource::<ActiveGrenades>().0.len(),
        1,
        "Disconnected player cooking grenade must drop live ActiveGrenade"
    );
    assert!(
        grenade_events(&pkts_disc)
            .iter()
            .any(|e| e.event_kind == GRENADE_EVENT_SPAWN_THROWN)
    );
    let pkts_disc_det = server.ticks_all(78);
    assert!(
        grenade_events(&pkts_disc_det)
            .iter()
            .any(|e| e.event_kind == GRENADE_EVENT_DETONATE)
    );
    server.ticks_all(4);
    assert!(
        server.npc_clone(disc_npc).medical.total_hp() < 440.0,
        "Dropped cooked grenade after disconnect must explode and hit nearby NPC"
    );

    // Case D: Instant headshot kill (LifeState::Dead) while cooking drops live grenade and explodes.
    *server
        .dim_world()
        .get_mut::<PlayerMedical>(player_a)
        .unwrap() = PlayerMedical(PlayerMedicalState::new());
    {
        let world = server.dim_world();
        world.get_mut::<Transform>(player_a).unwrap().translation =
            DVec3::new(-12.0, ground_y, 10.0);
    }
    let dead_npc = server.spawn_npc(GlamDVec3::new(-10.5, ground_y, 10.0), 0.0);
    assert!(server.give_item_count(player_a, ITEM_ID_M67_FRAG_GRENADE, 1, Some(1), true));
    server.select_slot(player_a, 1);
    let eye_dead = DVec3::new(-12.0, ground_y + 1.62, 10.0);
    server.send_sector0(
        sess_a,
        &ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
            grenade_id: ITEM_ID_M67_FRAG_GRENADE.into(),
            action: GRENADE_ACTION_START_PIN_PULL,
            eye_pos: eye_dead.to_array(),
            throw_dir: [0.0, 0.0, -1.0],
        }),
    );
    server.ticks_all(1);
    server.send_sector0(
        sess_a,
        &ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
            grenade_id: ITEM_ID_M67_FRAG_GRENADE.into(),
            action: GRENADE_ACTION_START_COOK,
            eye_pos: eye_dead.to_array(),
            throw_dir: [0.0, 0.0, -1.0],
        }),
    );
    server.ticks_all(10); // cooked 0.50 s
    // CancelPin after StartCook MUST be ignored!
    server.send_sector0(
        sess_a,
        &ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
            grenade_id: ITEM_ID_M67_FRAG_GRENADE.into(),
            action: GRENADE_ACTION_CANCEL_PIN,
            eye_pos: eye_dead.to_array(),
            throw_dir: [0.0, 0.0, -1.0],
        }),
    );
    server
        .dim_world()
        .write_message(PlayerMedicalDamageEvent::simple(
            player_a,
            BodyZone::Head,
            100.0,
            DamageCause::Ballistic,
            [0.0; 3],
        ));
    let pkts_dead_drop = server.ticks_all(1);
    assert_eq!(
        server
            .dim_world()
            .get::<PlayerMedical>(player_a)
            .unwrap()
            .0
            .life_state,
        LifeState::Dead
    );
    assert_eq!(server.dim_world().resource::<ActiveGrenades>().0.len(), 1);
    assert!(
        grenade_events(&pkts_dead_drop)
            .iter()
            .any(|e| e.event_kind == GRENADE_EVENT_SPAWN_THROWN)
    );
    let pkts_dead_det = server.ticks_all(78);
    assert!(
        grenade_events(&pkts_dead_det)
            .iter()
            .any(|e| e.event_kind == GRENADE_EVENT_DETONATE)
    );
    server.ticks_all(4);
    assert!(
        server.npc_clone(dead_npc).medical.total_hp() < 440.0,
        "Dropped cooked grenade after instant Dead state must explode and hit nearby NPC"
    );
}

#[test]
fn uncooked_grenade_throw_pops_spoon_with_full_fuze_and_enclosed_seat_blocks_throw() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let abrams_id = server.spawn_vehicle(
        "m1a2_sepv3_abrams",
        GlamDVec3::new(0.0, ground_y, 0.0),
        0.0,
        TEAM_FRIENDLY,
    );
    server.ticks_all(1);

    let (_anchor, session) = server.join_player_facing(
        OPERATOR_UUID,
        "Operator",
        DVec3::new(3.0, ground_y, 0.0),
        90.0,
        0.0,
    );
    let player = server.player_entity(session);
    assert!(server.give_item_count(player, ITEM_ID_M67_FRAG_GRENADE, 2, Some(1), false));
    server.select_slot(player, 1);

    // 1) Enclosed seat blocks grenade pin pull and leaves stack intact.
    server.send_sector0(
        session,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: abrams_id,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(1);
    server.send_sector0(
        session,
        &ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
            grenade_id: ITEM_ID_M67_FRAG_GRENADE.into(),
            action: GRENADE_ACTION_START_PIN_PULL,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            throw_dir: [1.0, 0.0, 0.0],
        }),
    );
    server.ticks_all(1);
    assert!(
        server
            .dim_world()
            .resource::<PlayerGrenadeHands>()
            .0
            .is_empty()
    );
    assert_eq!(
        server.count_item_anywhere(player, ITEM_ID_M67_FRAG_GRENADE),
        2
    );

    server.send_sector0(
        session,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Exit,
            vehicle_id: abrams_id,
            seat_id: String::new(),
        }),
    );
    server.ticks_all(1);

    // 2) Uncooked StartPinPull -> ThrowHigh pops spoon on throw and spawns with full 4.20s fuze.
    let tf_pos = server
        .dim_world()
        .get::<Transform>(player)
        .unwrap()
        .translation;
    let eye = DVec3::new(tf_pos.x, tf_pos.y + 1.62, tf_pos.z);
    server.send_sector0(
        session,
        &ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
            grenade_id: ITEM_ID_M67_FRAG_GRENADE.into(),
            action: GRENADE_ACTION_START_PIN_PULL,
            eye_pos: eye.to_array(),
            throw_dir: [1.0, 0.0, 0.0],
        }),
    );
    server.ticks_all(1);
    server.send_sector0(
        session,
        &ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
            grenade_id: ITEM_ID_M67_FRAG_GRENADE.into(),
            action: GRENADE_ACTION_THROW_HIGH,
            eye_pos: eye.to_array(),
            throw_dir: [1.0, 0.1, 0.0],
        }),
    );
    let pkts = server.ticks_all(1);
    let evs = grenade_events(&pkts);
    assert!(
        evs.iter()
            .any(|e| e.event_kind == GRENADE_EVENT_SPOON_POPPED)
    );
    let spawn_ev = evs
        .iter()
        .find(|e| e.event_kind == GRENADE_EVENT_SPAWN_THROWN)
        .expect("uncooked throw spawns grenade");
    assert!((spawn_ev.remaining_fuze_s - 4.20).abs() < 0.12);
    assert_eq!(
        server.count_item_anywhere(player, ITEM_ID_M67_FRAG_GRENADE),
        1
    );
}

#[test]
fn thrown_ew_jammer_sticks_magnetically_to_abrams_and_deploys_on_ground() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);

    // Spawn Abrams at z = 0.0 (5.0 m ahead of player at z = 5.0)
    let abrams_pos = GlamDVec3::new(0.0, ground_y, 0.0);
    let abrams_id = server.spawn_vehicle("m1a2_sepv3_abrams", abrams_pos, 0.0, TEAM_FRIENDLY);
    server.ticks_all(1);

    let (_anchor, session) = server.join_player_facing(
        OPERATOR_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 5.0),
        180.0,
        0.0,
    );
    let player = server.player_entity(session);

    // 1) ThrowEwJammer towards Abrams 5.0 m ahead -> flies parabolically (7.5 m/s) and sticks magnetically onto Abrams!
    assert!(server.give_item_count(player, ITEM_ID_EW_JAMMER_DOME, 1, Some(1), false));
    server.select_slot(player, 1);

    let eye = DVec3::new(0.0, ground_y + 1.62, 5.0);
    server.send_sector0(
        session,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 0, // ThrowEwJammer
            target_uav_id: 0,
            eye_pos: eye.to_array(),
            look_dir: [0.0, 0.24, -0.97],
            drone_id: String::new(),
            battery_installed: false,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    // Same-tick duplicate packet must not double-spawn!
    server.send_sector0(
        session,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 0,
            target_uav_id: 0,
            eye_pos: eye.to_array(),
            look_dir: [0.0, 0.24, -0.97],
            drone_id: String::new(),
            battery_installed: false,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    let pkts_launch = server.ticks_all(1);
    let sync_launch_first = latest_ew_sync(&pkts_launch).expect(
        "throwing the only carried jammer must broadcast empty EwJammerRadioSync immediately",
    );
    assert!(
        sync_launch_first.jammers.is_empty(),
        "launched jammer must clear Carried entry on launch tick while in flight"
    );
    assert_eq!(
        server.count_item_anywhere(player, ITEM_ID_EW_JAMMER_DOME),
        0,
        "ThrowEwJammer must consume held ew_jammer_dome"
    );
    assert_eq!(
        server
            .dim_world()
            .resource::<ActiveThrownEwJammers>()
            .0
            .len(),
        1,
        "Exactly 1 parabolic ThrownEwJammer must launch on first tick"
    );

    // Advance flight up to 30 ticks until it hits Abrams and attaches.
    let mut all_pkts = pkts_launch;
    all_pkts.extend(server.ticks_all(25));

    assert!(
        server
            .dim_world()
            .resource::<ActiveThrownEwJammers>()
            .0
            .is_empty(),
        "ThrownEwJammer must impact Abrams within 1.3 s"
    );
    let sync = latest_ew_sync(&all_pkts).expect("EwJammerRadioSync emitted");
    assert_eq!(sync.jammers.len(), 1);
    let mounted = &sync.jammers[0];
    assert_eq!(mounted.placement_mode, PlacementMode::VehicleMounted as u8);
    assert_eq!(mounted.attach_vehicle_id, abrams_id);
    assert!(
        mounted.attach_bone.contains("turret") || mounted.attach_bone.contains("bustle"),
        "expected throw aimed high onto Abrams to stick magnetically onto turret bone, got `{}`",
        mounted.attach_bone
    );
    let expected_vehicle_radius =
        sector0_radio::EwJamMode::UavOnly.effective_radius_m(PlacementMode::VehicleMounted);
    assert!(
        (mounted.radius_m - expected_vehicle_radius).abs() < 1e-3,
        "expected VehicleMounted UavOnly radius {expected_vehicle_radius}, got {}",
        mounted.radius_m
    );
    assert!(
        mounted.battery_ratio < 0.0,
        "vehicle generator power expected"
    );
    assert!(mounted.active);

    let vs = latest_vehicle_state(&all_pkts, abrams_id).expect("VehicleState emitted");
    assert_ne!(
        vs.ext_flags & EXT_FLAG_EW_JAMMER_MOUNTED,
        0,
        "VehicleState must advertise EXT_FLAG_EW_JAMMER_MOUNTED"
    );

    // Move Abrams chassis and rotate turret to confirm magnetically mounted jammer follows turret bone!
    let before_jammer_pos = mounted.pos;
    {
        let world = server.dim_world();
        let abrams_ent = *world.resource::<VehicleIndex>().0.get(&abrams_id).unwrap();
        let mut abrams = world.get_mut::<Vehicle>(abrams_ent).unwrap();
        abrams.chassis.pos.x += 2.5;
        abrams.turret.yaw_rad = std::f32::consts::FRAC_PI_2;
    }
    let pkts_moved = server.ticks_all(1);
    let sync_moved = latest_ew_sync(&pkts_moved).expect("EwJammerRadioSync after chassis move");
    assert!(
        sync_moved.jammers[0].pos[0] != before_jammer_pos[0]
            && sync_moved.jammers[0].pos[2] != before_jammer_pos[2],
        "thrown magnetically mounted jammer must track rotated Abrams turret bone"
    );

    // 2) Toggle Carried EW jammer active first, then ThrowEwJammer onto open ground ->
    // carried entry disappears immediately on launch tick sync, then deploys GroundDeployed (55.0 m).
    {
        let world = server.dim_world();
        world.get_mut::<Transform>(player).unwrap().translation = DVec3::new(15.0, ground_y, 12.0);
    }
    assert!(server.give_item_count(player, ITEM_ID_EW_JAMMER_DOME, 1, Some(1), true));
    server.select_slot(player, 1);

    let eye_ground = DVec3::new(15.0, ground_y + 1.62, 12.0);
    server.send_sector0(
        session,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 3, // ToggleCarried
            target_jammer_id: 0,
            vehicle_id: 0,
            eye_pos: eye_ground.to_array(),
            look_dir: [0.0, 0.0, 1.0],
        }),
    );
    let pkts_carried = server.ticks_all(1);
    let sync_carried = latest_ew_sync(&pkts_carried).expect("carried EW sync emitted");
    assert!(
        sync_carried
            .jammers
            .iter()
            .any(|j| j.placement_mode == PlacementMode::Carried as u8 && j.active),
        "carried dome should be active before throwing"
    );

    server.send_sector0(
        session,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 0, // ThrowEwJammer
            target_uav_id: 0,
            eye_pos: eye_ground.to_array(),
            look_dir: [0.0, -0.1, 0.995],
            drone_id: String::new(),
            battery_installed: false,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    let pkts_launch_ground = server.ticks_all(1);
    let sync_launch_ground = latest_ew_sync(&pkts_launch_ground)
        .expect("throwing active carried dome must immediately broadcast EwJammerRadioSync");
    assert!(
        !sync_launch_ground
            .jammers
            .iter()
            .any(|j| j.placement_mode == PlacementMode::Carried as u8),
        "carried dome must be removed on launch tick sync while projectile is in flight"
    );
    let pkts_ground = server.ticks_all(29);
    assert!(
        server
            .dim_world()
            .resource::<ActiveThrownEwJammers>()
            .0
            .is_empty()
    );
    let sync_ground = latest_ew_sync(&pkts_ground).expect("EwJammerRadioSync emitted");
    let ground_j = sync_ground
        .jammers
        .iter()
        .find(|j| j.placement_mode == PlacementMode::GroundDeployed as u8)
        .expect("GroundDeployed jammer present");
    let expected_ground_radius =
        sector0_radio::EwJamMode::UavOnly.effective_radius_m(PlacementMode::GroundDeployed);
    assert!(
        (ground_j.radius_m - expected_ground_radius).abs() < 1e-3,
        "expected GroundDeployed UavOnly radius {expected_ground_radius}, got {}",
        ground_j.radius_m
    );
    assert!(ground_j.battery_ratio > 0.0 && ground_j.battery_ratio <= 1.0);
    assert!(ground_j.active);

    // 3) Enclosed seat cannot throw ew_jammer_dome!
    {
        let world = server.dim_world();
        world.get_mut::<Transform>(player).unwrap().translation = DVec3::new(2.8, ground_y, 0.0);
    }
    server.send_sector0(
        session,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: abrams_id,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(1);
    assert!(server.give_item_count(player, ITEM_ID_EW_JAMMER_DOME, 1, Some(1), true));
    server.send_sector0(
        session,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 0,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            drone_id: String::new(),
            battery_installed: false,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    server.ticks_all(1);
    assert!(
        server
            .dim_world()
            .resource::<ActiveThrownEwJammers>()
            .0
            .is_empty()
    );
    assert_eq!(
        server.count_item_anywhere(player, ITEM_ID_EW_JAMMER_DOME),
        1
    );
}
