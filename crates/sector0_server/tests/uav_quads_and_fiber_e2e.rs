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
use glam::{DVec3 as GlamDVec3, Vec3};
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
use mcrs_minecraft_vanilla_inventory::{VanillaInventoryPlugin, VanillaInventoryRequests};
use mcrs_voxel::{BlockPos, BlockStateId, LocalPos, SectionPos};
use sector0_data::ammo::{ShellDef, ShellKind};
use sector0_medical::{BodyZone, DamageCause};
use sector0_protocol::messages::{
    ClientMessage, FPV_INPUT_FLAG_DETONATE_MANUAL, FPV_INPUT_FLAG_RTH_REQUEST, FpvControlInputMsg,
    ImpactKind, NpcPosture, SeatActionKind, SeatActionMsg, ServerMessage, UAV_FLAG_ENGINE_DAMAGED,
    UAV_FLAG_EW_LOST_LINK, UAV_FLAG_FIBER_OPTIC, UAV_FLAG_OPERATOR_LIVE, UAV_FLAG_PAYLOAD_ATTACHED,
    UAV_FLAG_WARHEAD_ARMED, UavDropProjectileMsg, UavEquipmentActionMsg, UavFlightPhase,
    UavGimbalControlMsg, UavPayloadDropMsg, UavSpawnMsg, UavStateEntry,
};
use sector0_protocol::{decode_server, encode_client};
use sector0_server::Sector0ServerPlugin;
use sector0_server::ballistics_plugin::{ActiveProjectiles, PendingProjectileSpawn};
use sector0_server::destruct_plugin::ExplosionRequest;
use sector0_server::equipment_items::{
    EquipmentRequestSource, ITEM_ID_F1_FRAG_GRENADE, ITEM_ID_FIBER_SPOOL_MODULE,
    ITEM_ID_FPV_CONTROLLER, ITEM_ID_FPV_GOGGLES, ITEM_ID_FPV_QUAD_10, ITEM_ID_HEDP_DROP_MUN,
    ITEM_ID_MAVIC_3T, ITEM_ID_MAVIC_RC, ITEM_ID_OG7V_WARHEAD, ITEM_ID_PG7VL_WARHEAD,
    ITEM_ID_TACTICAL_RADIO, ITEM_ID_UAV_BATTERY, ITEM_ID_VOG_17_DROP,
    give_equipment_item_with_count, place_equipment_in_slot, player_count_item_anywhere,
};
use sector0_server::ew_jammer_plugin::EwJammerRegistry;
use sector0_server::intel_plugin::{TEAM_ENEMY, TEAM_FRIENDLY};
use sector0_server::medical_plugin::PlayerMedicalDamageEvent;
use sector0_server::npc_plugin::{RagdollNpc, spawn_ragdoll_npc};
use sector0_server::proving_ground::{
    EnableProvingGroundQaEwPlugin, GROUND_SURFACE_Y, ProvingGroundState, QA_EW_TANK_SPAWN,
    SHAHED_LAUNCHER_SPAWN, TARGET_ABRAMS_SPAWN,
};
use sector0_server::uav_plugin::{
    PreppedDroneLoadouts, UavCameraStreamActive, UavCatalog, UavFlightDynamics, UavRegistry,
};
use sector0_server::vehicle_plugin::{
    NextIds, Vehicle, VehicleCatalog, VehicleIndex, spawn_vehicle_with_team,
};

const OP_UUID: Uuid = Uuid::from_u128(0x000F_7001_0001);
const ALLY_UUID: Uuid = Uuid::from_u128(0x000F_7001_0002);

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
    fn start(qa_ew: bool) -> Self {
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
        if qa_ew {
            use mcrs_minecraft_engine_world::world::sub_app::AddDimensionPlugins;
            app.add_dimension_plugin(EnableProvingGroundQaEwPlugin);
        }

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
        server.load_flat_columns(-7..=3, -10..=3);
        server.ticks_all(3);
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
            .expect("spawn vehicle runs")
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
            .expect("spawn npc runs")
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

    fn vehicle_clone(&mut self, vehicle_id: u32) -> Vehicle {
        let world = self.dim_world();
        world
            .query::<&Vehicle>()
            .iter(world)
            .find(|v| v.id == vehicle_id)
            .expect("vehicle exists")
            .clone()
    }

    fn give_item_count(
        &mut self,
        player: Entity,
        item_id: &str,
        count: u8,
        slot: Option<u8>,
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

    fn fill_all_main_slots_with_radio(&mut self, player: Entity) {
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
                    for idx in 0..36_u16 {
                        if slots.get(usize::from(idx)).is_none() {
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
            .expect("fill_all_main_slots_with_radio runs");
        self.ticks_all(1);
    }

    fn mount_enemy_jammer_on_vehicle(&mut self, veh_id: u32) {
        {
            let world = self.dim_world();
            let v_ent = *world.resource::<VehicleIndex>().0.get(&veh_id).unwrap();
            let v = world.get::<Vehicle>(v_ent).unwrap().clone();
            let cat = world.resource::<VehicleCatalog>().clone();
            let spec = cat.get(&v.spec_id).unwrap().clone();
            let geo = cat.geo(&v.spec_id).unwrap().clone();
            world
                .resource_mut::<EwJammerRegistry>()
                .mount_system_vehicle_jammer(
                    v_ent,
                    veh_id,
                    TEAM_ENEMY,
                    &spec,
                    &geo,
                    &v,
                    sector0_radio::EwJamMode::UavOnly,
                );
        }
        self.ticks_all(1);
    }

    fn spawn_bullet(
        &mut self,
        caliber_mm: f32,
        origin: GlamDVec3,
        dir: GlamDVec3,
        speed_mps: f32,
        team_id: u8,
    ) {
        let shell = ShellDef {
            id: "test_127mm".into(),
            display_name: "12.7mm AP".into(),
            kind: ShellKind::Bullet,
            caliber_mm,
            mass_kg: 0.045,
            muzzle_velocity_mps: speed_mps,
            pen_0deg_mm: 24.0,
            pen_60deg_mm: 10.0,
            normalization_deg: 2.0,
            ricochet_start_deg: 75.0,
            ricochet_guaranteed_deg: 85.0,
            explosive_mass_kg: 0.0,
            blast_radius_m: 0.0,
            spall_cone_deg: 10.0,
            spall_rays: 0,
            drag_coeff: 0.0005,
            max_flight_time_s: 3.0,
            projectile_model_id: None,
            projectile_render_scale: 1.0,
            propellant_charges: Vec::new(),
            rocket_motor: None,
            guidance: None,
            smoke_cloud_radius_m: 0.0,
            smoke_cloud_duration_s: 0.0,
            smoke_blocks_thermal: false,
        };
        let world = self.dim_world();
        world.write_message(PendingProjectileSpawn {
            owner_vehicle_id: 9999,
            owner_team_id: team_id,
            shooter_player: None,
            shell,
            origin,
            dir: dir.normalize(),
            seed: 42,
            guidance: None,
            motor_burn_s: 0.0,
            motor_accel_mps2: 0.0,
        });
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

fn decode_packets_for(
    packets: &[OutboundPlayerPacket],
    session: PlayerSession,
) -> Vec<ServerMessage> {
    let custom_payload_id = row_of(game_clientbound::NAMES, "custom_payload").unwrap();
    let mut out = Vec::new();
    for pkt in packets {
        if pkt.session != session {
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

fn latest_uav_state(msgs: &[ServerMessage], uav_id: u32) -> Option<UavStateEntry> {
    msgs.iter().rev().find_map(|m| match m {
        ServerMessage::UavStateBatch(b) => b.entries.iter().find(|e| e.uav_id == uav_id).copied(),
        _ => None,
    })
}

#[test]
fn fpv_radio_jammed_vs_fiber_immunes_and_snaps_on_blast_tracks_bend_and_proving_ground() {
    let mut s = TestServer::start(true);
    let ground_y = f64::from(GROUND_SURFACE_Y);

    // 1) Proving ground QA invariants: shahed_launcher_rail at [-14, -60, 6] + enemy EW tank.
    {
        let world = s.dim_world();
        let pg = world.resource::<ProvingGroundState>().clone();
        let rail_id = pg
            .shahed_launcher_id
            .expect("proving ground pre-positions shahed_launcher_rail");
        let reg = world.resource::<UavRegistry>();
        let rail = reg
            .find_launcher(rail_id)
            .expect("pre-positioned shahed_launcher_rail in registry");
        assert_eq!(rail.spec_id, "shahed_launcher_rail");
        assert!(
            rail.pos
                .distance(GlamDVec3::from_array(SHAHED_LAUNCHER_SPAWN))
                < 0.25,
            "shahed_launcher_rail must sit at {:?}, got {:?}",
            SHAHED_LAUNCHER_SPAWN,
            rail.pos
        );
        let qa_ew_vid = pg
            .qa_ew_vehicle_id
            .expect("QA proving ground spawns enemy tank under active EW jammer");
        let qa_veh_ent = *world.resource::<VehicleIndex>().0.get(&qa_ew_vid).unwrap();
        let qa_veh_pos = world.get::<Vehicle>(qa_veh_ent).unwrap().chassis.pos;
        assert!(
            qa_veh_pos.distance(GlamDVec3::from_array(QA_EW_TANK_SPAWN)) < 0.5,
            "QA EW tank must spawn at isolated lane {:?}",
            QA_EW_TANK_SPAWN
        );
        assert!(
            qa_veh_pos.distance(GlamDVec3::from_array(TARGET_ABRAMS_SPAWN)) > 80.0
                && qa_veh_pos.distance(GlamDVec3::from_array(SHAHED_LAUNCHER_SPAWN)) > 80.0,
            "QA EW tank must stay cleanly outside r_eff=65m of main target Abrams and Shahed launcher, got {qa_veh_pos:?}"
        );
        let jam_reg = world.resource::<EwJammerRegistry>();
        assert!(
            jam_reg.vehicle_has_mounted_jammer(qa_ew_vid),
            "QA enemy tank #{qa_ew_vid} must have active ew_jammer_dome mounted (pg={pg:?}, jammers={:?})",
            jam_reg.jammers()
        );
    }

    let (_op_anchor, op_sess) = s.join_player_facing(
        OP_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 0.0),
        0.0,
        0.0,
    );
    let (_ally_anchor, _ally_sess) =
        s.join_player_facing(ALLY_UUID, "Ally", DVec3::new(4.0, ground_y, 0.0), 0.0, 0.0);
    let op_ent = s.player_entity(op_sess);

    assert!(s.give_item_count(op_ent, ITEM_ID_FPV_QUAD_10, 4, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_FPV_CONTROLLER, 1, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_FPV_GOGGLES, 1, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_UAV_BATTERY, 4, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_PG7VL_WARHEAD, 4, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_FIBER_SPOOL_MODULE, 3, None));

    // Spawn enemy Abrams with active enemy EW jammer dome at z = -110.
    let abrams_pos = GlamDVec3::new(0.0, ground_y, -110.0);
    let abrams_id = s.spawn_vehicle("m1a2_sepv3_abrams", abrams_pos, 0.0, TEAM_ENEMY);
    s.ticks_all(1);
    s.mount_enemy_jammer_on_vehicle(abrams_id);

    // 2) PreppedDroneLoadouts battery gate: Configure with battery_installed=false -> LaunchQuad REJECTED!
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5, // ConfigureDroneLoadout
            target_uav_id: 0,
            eye_pos: [0.0; 3],
            look_dir: [0.0; 3],
            drone_id: ITEM_ID_FPV_QUAD_10.into(),
            battery_installed: false,
            payload_id: ITEM_ID_PG7VL_WARHEAD.into(),
            fiber_spool: false,
        }),
    );
    s.ticks_all(2);
    assert_eq!(
        s.count_item_anywhere(op_ent, ITEM_ID_PG7VL_WARHEAD),
        3,
        "ConfigureDroneLoadout must honestly consume attached warhead"
    );
    assert_eq!(s.count_item_anywhere(op_ent, ITEM_ID_UAV_BATTERY), 4);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 3, // LaunchQuad without battery!
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            drone_id: ITEM_ID_FPV_QUAD_10.into(),
            battery_installed: true, // client attempts to spoof battery=true!
            payload_id: ITEM_ID_PG7VL_WARHEAD.into(),
            fiber_spool: false,
        }),
    );
    let bad_launch = decode_all_packets(&s.ticks_all(2));
    assert!(
        bad_launch
            .iter()
            .all(|m| !matches!(m, ServerMessage::UavSpawn(_))),
        "LaunchQuad must reject unbatteried FPV even if client spoofs battery_installed=true"
    );
    assert_eq!(s.count_item_anywhere(op_ent, ITEM_ID_FPV_QUAD_10), 4);

    // Install battery & launch Radio FPV.
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0; 3],
            look_dir: [0.0; 3],
            drone_id: ITEM_ID_FPV_QUAD_10.into(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.into(),
            fiber_spool: false,
        }),
    );
    s.ticks_all(2);
    assert_eq!(s.count_item_anywhere(op_ent, ITEM_ID_UAV_BATTERY), 3);

    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 3, // LaunchQuad
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.25, -0.968],
            drone_id: ITEM_ID_FPV_QUAD_10.into(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.into(),
            fiber_spool: true, // client attempts to spoof fiber_spool=true without configuring it!
        }),
    );
    let radio_launch_pkts = s.ticks_all(2);
    let radio_launch_msgs = decode_all_packets(&radio_launch_pkts);
    let radio_spawn: UavSpawnMsg = radio_launch_msgs
        .iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) => Some(u.clone()),
            _ => None,
        })
        .expect("Radio FPV spawns");
    assert_eq!(radio_spawn.spec_id, ITEM_ID_FPV_QUAD_10);
    assert_eq!(radio_spawn.payload_id, ITEM_ID_PG7VL_WARHEAD);
    assert_eq!(
        radio_spawn.flags & UAV_FLAG_FIBER_OPTIC,
        0,
        "server must ignore spoofed fiber_spool=true and follow PreppedDroneLoadouts"
    );
    assert_ne!(radio_spawn.flags & UAV_FLAG_PAYLOAD_ATTACHED, 0);
    let radio_id = radio_spawn.uav_id;

    // Climb gently (~6-7 m AGL) and verify PeerUavVisualSync goggles_down == true while flying FPV live.
    let mut saw_goggles_down = false;
    for seq in 1..=14_u32 {
        s.send_sector0(
            op_sess,
            &ClientMessage::FpvControlInput(FpvControlInputMsg {
                uav_id: radio_id,
                seq,
                flight_mode: 0,
                throttle: 0.45,
                pitch: 0.5,
                roll: 0.0,
                yaw: 0.0,
                cam_tilt_deg: 25.0,
                flags: 0,
            }),
        );
        for m in decode_all_packets(&s.ticks_all(1)) {
            if let ServerMessage::PeerUavVisualSync(sync) = m
                && sync
                    .peers
                    .iter()
                    .any(|p| p.operator_live && p.goggles_down && p.goggles_worn)
            {
                saw_goggles_down = true;
            }
        }
    }
    assert!(
        saw_goggles_down,
        "PeerUavVisualSync must advertise goggles_down=true while operator pilots FPV live"
    );

    // Drive Radio FPV forward at ~5 m AGL straight into EW Abrams (within <= 15 m) -> link_q < 0.05 & ballistic fall!
    let mut radio_jammed_below_005 = false;
    let mut radio_entered_failsafe_fall = false;
    let mut radio_despawned = false;
    for seq in 15..=200_u32 {
        let uav_pose = {
            let world = s.dim_world();
            world
                .resource::<UavRegistry>()
                .find_uav(radio_id)
                .map(|u| (u.pos(), u.yaw_rad()))
        };
        let (throttle, yaw_cmd) = if let Some((pos_u, yaw_u)) = uav_pose {
            let thr = ((ground_y + 5.0 - pos_u.y) as f32 * 0.25).clamp(-0.5, 0.5);
            let to_x = abrams_pos.x - pos_u.x;
            let to_z = abrams_pos.z - pos_u.z;
            let want_yaw = (-to_x).atan2(-to_z) as f32;
            let mut diff = want_yaw - yaw_u;
            while diff > std::f32::consts::PI {
                diff -= std::f32::consts::TAU;
            }
            while diff < -std::f32::consts::PI {
                diff += std::f32::consts::TAU;
            }
            (thr, (-diff).clamp(-1.0, 1.0))
        } else {
            (0.0, 0.0)
        };
        s.send_sector0(
            op_sess,
            &ClientMessage::FpvControlInput(FpvControlInputMsg {
                uav_id: radio_id,
                seq,
                flight_mode: 0,
                throttle,
                pitch: 1.0,
                roll: 0.0,
                yaw: yaw_cmd,
                cam_tilt_deg: 25.0,
                flags: 0,
            }),
        );
        let pkts = s.ticks_all(1);
        let msgs = decode_all_packets(&pkts);
        let dist_to_abrams = {
            let world = s.dim_world();
            world
                .resource::<UavRegistry>()
                .find_uav(radio_id)
                .map(|u| u.pos().distance(abrams_pos + GlamDVec3::Y * 1.5))
        };
        for m in &msgs {
            if let ServerMessage::FpvLinkTelemetry(t) = m
                && t.uav_id == radio_id
                && t.link_q < 0.05
            {
                radio_jammed_below_005 = true;
            }
            if let Some(st) = latest_uav_state(&msgs, radio_id)
                && st.flight_phase == UavFlightPhase::FailsafeRthOrHover
                && st.prop_rpm == 0.0
            {
                radio_entered_failsafe_fall = true;
            }
            if let ServerMessage::UavDespawn(d) = m
                && d.uav_id == radio_id
            {
                radio_despawned = true;
            }
        }
        if dist_to_abrams.is_some_and(|d| d < 18.0) && radio_jammed_below_005 {
            // Let ballistic fall hit ground.
            if radio_entered_failsafe_fall && radio_despawned {
                break;
            }
        }
    }
    assert!(
        radio_jammed_below_005,
        "Radio fpv_quad_10 near active ew_jammer_dome must drop below link_q < 0.05"
    );
    assert!(
        radio_entered_failsafe_fall,
        "Jammed Radio fpv_quad_10 must lose motor thrust (FailsafeRthOrHover, rpm=0) and fall"
    );

    // 3) Fiber-optic FPV with pg7vl_warhead: immune (link_q == 1.00) & penetrates Abrams 35-45 mm engine deck!
    // Spawn operator at z = -60 (50 m south of enemy Abrams, >= 15 m arming range).
    {
        let world = s.dim_world();
        if let Some(mut tf) = world.get_mut::<Transform>(op_ent) {
            tf.translation = DVec3::new(0.0, ground_y, -60.0);
        }
    }
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0; 3],
            look_dir: [0.0; 3],
            drone_id: ITEM_ID_FPV_QUAD_10.into(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.into(),
            fiber_spool: true,
        }),
    );
    s.ticks_all(2);
    assert_eq!(s.count_item_anywhere(op_ent, ITEM_ID_FIBER_SPOOL_MODULE), 2);

    let engine_hp_before = s
        .vehicle_clone(abrams_id)
        .damage
        .find_module("engine")
        .expect("abrams engine")
        .hp;

    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 3,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, -60.0],
            look_dir: [0.0, 0.25, -0.968],
            drone_id: ITEM_ID_FPV_QUAD_10.into(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.into(),
            fiber_spool: true,
        }),
    );
    let f_launch_pkts = s.ticks_all(2);
    let f_launch_msgs = decode_all_packets(&f_launch_pkts);
    let fiber_spawn = f_launch_msgs
        .iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) if u.uav_id != radio_id => Some(u.clone()),
            _ => None,
        })
        .expect("Fiber FPV spawns");
    assert_ne!(fiber_spawn.flags & UAV_FLAG_FIBER_OPTIC, 0);
    let fiber_id = fiber_spawn.uav_id;

    // Climb first, fly over EW-protected Abrams engine deck (z = -107), verify link_q == 1.00, then dive into deck.
    let mut saw_clean_link_inside_ew = false;
    let mut saw_pg7vl_pen_xray = false;
    for seq in 1..=160_u32 {
        let uav_pos = {
            let world = s.dim_world();
            world
                .resource::<UavRegistry>()
                .find_uav(fiber_id)
                .map(|u| u.pos())
        };
        let Some(upos) = uav_pos else {
            break;
        };
        let target = abrams_pos + GlamDVec3::new(0.0, 1.56, 3.25); // Abrams hull_engine_deck_plate
        let dz = upos.z - target.z;
        let (pitch, throttle) = if upos.y < ground_y + 16.0 && dz > 16.0 {
            (0.65, 1.0)
        } else if dz > 14.0 {
            (0.95, 0.0)
        } else {
            // Guide directly down onto engine deck plate without overshooting turret bustle.
            let p = ((upos.z - target.z) / 14.0).clamp(-1.0, 1.0) as f32;
            let t = ((target.y - upos.y) / 8.0).clamp(-1.0, 1.0) as f32;
            (p, t)
        };
        s.send_sector0(
            op_sess,
            &ClientMessage::FpvControlInput(FpvControlInputMsg {
                uav_id: fiber_id,
                seq,
                flight_mode: 0,
                throttle,
                pitch,
                roll: 0.0,
                yaw: 0.0,
                cam_tilt_deg: 25.0,
                flags: 0,
            }),
        );
        let pkts = s.ticks_all(1);
        for m in decode_all_packets(&pkts) {
            if let ServerMessage::FpvLinkTelemetry(t) = &m
                && t.uav_id == fiber_id
                && upos.distance(abrams_pos) < 30.0
            {
                assert!(
                    (t.link_q - 1.0).abs() < 1e-4 && t.jammer_intensity == 0.0,
                    "Fiber-optic FPV inside active EW jammer must keep link_q==1.0 & jammer==0.0, got {:?}",
                    t
                );
                saw_clean_link_inside_ew = true;
            }
            if let ServerMessage::XRayHit(x) = m
                && x.target_vehicle_id == abrams_id
                && x.impact_kind == ImpactKind::Penetration
            {
                saw_pg7vl_pen_xray = true;
            }
        }
    }
    assert!(saw_clean_link_inside_ew);
    assert!(
        saw_pg7vl_pen_xray,
        "PG-7VL on fiber FPV must penetrate Abrams 35-45 mm engine deck roof"
    );
    let engine_hp_after = s
        .vehicle_clone(abrams_id)
        .damage
        .find_module("engine")
        .expect("abrams engine")
        .hp;
    assert!(
        engine_hp_after < engine_hp_before,
        "PG-7VL penetration of Abrams engine deck must damage engine ({engine_hp_after} vs {engine_hp_before})"
    );

    // 4) Fiber snap via explosion (blast_power >= 2.0) + immunity to weak blast (< 2.0) + moving tank track crush!
    {
        let world = s.dim_world();
        if let Some(mut tf) = world.get_mut::<Transform>(op_ent) {
            tf.translation = DVec3::new(24.0, ground_y, 0.0);
        }
    }
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0; 3],
            look_dir: [0.0; 3],
            drone_id: ITEM_ID_FPV_QUAD_10.into(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.into(),
            fiber_spool: true,
        }),
    );
    s.ticks_all(2);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 3,
            target_uav_id: 0,
            eye_pos: [24.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.25, -0.968],
            drone_id: ITEM_ID_FPV_QUAD_10.into(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.into(),
            fiber_spool: true,
        }),
    );
    let f2_pkts = s.ticks_all(2);
    let fiber2_id = decode_all_packets(&f2_pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) => Some(u.uav_id),
            _ => None,
        })
        .expect("2nd Fiber FPV spawns");
    for seq in 1..=50_u32 {
        s.send_sector0(
            op_sess,
            &ClientMessage::FpvControlInput(FpvControlInputMsg {
                uav_id: fiber2_id,
                seq,
                flight_mode: 0,
                throttle: 0.15,
                pitch: 1.0,
                roll: 0.0,
                yaw: 0.0,
                cam_tilt_deg: 25.0,
                flags: 0,
            }),
        );
        s.ticks_all(1);
    }

    // Weak blast (blast_power = 1.5 < 2.0) right over midpoint of tether must NOT snap.
    s.dim_world().write_message(ExplosionRequest {
        center: GlamDVec3::new(24.0, ground_y + 0.5, -18.0),
        in_dir: Vec3::NEG_Y,
        seed: 7,
        blast_power: 1.5,
        blast_radius_m: 6.0,
        max_crater_depth: 0,
        exclude_player: None,
        ..Default::default()
    });
    s.ticks_all(2);
    assert!(
        !s.dim_world()
            .resource::<UavRegistry>()
            .find_uav(fiber2_id)
            .unwrap()
            .fiber_track
            .as_ref()
            .unwrap()
            .snapped,
        "blast_power < 2.0 must NOT snap fiber tether"
    );

    // Blast with blast_power = 2.5 >= 2.0 crossing tether MUST snap immediately!
    s.dim_world().write_message(ExplosionRequest {
        center: GlamDVec3::new(24.0, ground_y + 0.2, -18.0),
        in_dir: Vec3::NEG_Y,
        seed: 8,
        blast_power: 2.5,
        blast_radius_m: 5.0,
        max_crater_depth: 0,
        exclude_player: None,
        ..Default::default()
    });
    let blast_snap_msgs = decode_all_packets(&s.ticks_all(2));
    assert!(
        blast_snap_msgs.iter().any(|m| matches!(
            m,
            ServerMessage::FiberFilamentSync(f) if f.uav_id == fiber2_id && f.snapped
        )),
        "Explosion >= 2.0 intersecting tether must broadcast FiberFilamentSync(snapped=true)"
    );
    assert!(
        blast_snap_msgs.iter().any(|m| matches!(
            m,
            ServerMessage::FpvLinkTelemetry(t) if t.uav_id == fiber2_id && t.link_q == 0.0
        )),
        "Snapping fiber must immediately drop link_q to 0.0"
    );

    // Review Focus #4: Moving tank track/hull passing over ground-resting fiber node segment snaps tether!
    {
        let world = s.dim_world();
        if let Some(mut tf) = world.get_mut::<Transform>(op_ent) {
            tf.translation = DVec3::new(-24.0, ground_y, 0.0);
        }
    }
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0; 3],
            look_dir: [0.0; 3],
            drone_id: ITEM_ID_FPV_QUAD_10.into(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.into(),
            fiber_spool: true,
        }),
    );
    s.ticks_all(2);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 3,
            target_uav_id: 0,
            eye_pos: [-24.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.25, -0.968],
            drone_id: ITEM_ID_FPV_QUAD_10.into(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.into(),
            fiber_spool: true,
        }),
    );
    let f3_pkts = s.ticks_all(2);
    let fiber3_id = decode_all_packets(&f3_pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) => Some(u.uav_id),
            _ => None,
        })
        .expect("3rd Fiber FPV spawns");
    for seq in 1..=60_u32 {
        s.send_sector0(
            op_sess,
            &ClientMessage::FpvControlInput(FpvControlInputMsg {
                uav_id: fiber3_id,
                seq,
                flight_mode: 0,
                throttle: 0.1,
                pitch: 1.0,
                roll: 0.0,
                yaw: 0.0,
                cam_tilt_deg: 25.0,
                flags: 0,
            }),
        );
        s.ticks_all(1);
    }
    // Spawn tank just west of ground-draped tether (-24, y, -20) and drive its hull across x=-24!
    let crusher_id = s.spawn_vehicle(
        "m1a2_sepv3_abrams",
        GlamDVec3::new(-30.0, ground_y, -20.0),
        0.0,
        TEAM_ENEMY,
    );
    s.ticks_all(2);
    {
        let world = s.dim_world();
        let ent = *world.resource::<VehicleIndex>().0.get(&crusher_id).unwrap();
        let mut v = world.get_mut::<Vehicle>(ent).unwrap();
        v.chassis.pos.x = -24.0;
        v.chassis.vel = GlamDVec3::new(6.0, 0.0, 0.0);
    }
    let crush_msgs = decode_all_packets(&s.ticks_all(2));
    assert!(
        crush_msgs.iter().any(|m| matches!(
            m,
            ServerMessage::FiberFilamentSync(f) if f.uav_id == fiber3_id && f.snapped
        )),
        "Moving vehicle track/hull rolling over ground-draped fiber tether must snap fiber"
    );
}

#[test]
fn fpv_arming_gate_blocks_5m_detonation_and_og7v_spawns_60_frags() {
    let mut s = TestServer::start(false);
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_op_anchor, op_sess) = s.join_player_facing(
        OP_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 0.0),
        0.0,
        0.0,
    );
    let op_ent = s.player_entity(op_sess);
    assert!(s.give_item_count(op_ent, ITEM_ID_FPV_QUAD_10, 3, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_FPV_CONTROLLER, 1, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_FPV_GOGGLES, 1, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_UAV_BATTERY, 3, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_PG7VL_WARHEAD, 1, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_OG7V_WARHEAD, 2, None));

    // Brick wall 1.25 m in front of launch point (z = -3 => face at z = -2.0; < 2.5 m arming fuse).
    for bx in -2..=2 {
        for by in GROUND_SURFACE_Y..=(GROUND_SURFACE_Y + 4) {
            s.set_block(bx, by, -3, "minecraft:bricks");
        }
    }
    s.ticks_all(2);

    // 1) Launch PG-7VL FPV directly into wall at ~1.25 m (< 2.5 m safety fuse!).
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0; 3],
            look_dir: [0.0; 3],
            drone_id: ITEM_ID_FPV_QUAD_10.into(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.into(),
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
            drone_id: ITEM_ID_FPV_QUAD_10.into(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.into(),
            fiber_spool: false,
        }),
    );
    let pkts = s.ticks_all(2);
    let fpv1_id = decode_all_packets(&pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) => Some(u.uav_id),
            _ => None,
        })
        .expect("unarmed FPV spawns");

    let mut wall_crash = None;
    for seq in 1..=25_u32 {
        s.send_sector0(
            op_sess,
            &ClientMessage::FpvControlInput(FpvControlInputMsg {
                uav_id: fpv1_id,
                seq,
                flight_mode: 0,
                throttle: 0.0,
                pitch: 1.0,
                roll: 0.0,
                yaw: 0.0,
                cam_tilt_deg: 25.0,
                flags: 0,
            }),
        );
        for m in decode_all_packets(&s.ticks_all(1)) {
            if let ServerMessage::UavDespawn(d) = m
                && d.uav_id == fpv1_id
            {
                wall_crash = Some(d);
            }
        }
        if wall_crash.is_some() {
            break;
        }
    }
    let crash = wall_crash.expect("FPV hitting brick wall at 1.25 m must despawn");
    assert!(
        !crash.warhead_detonated,
        "FPV colliding at 1.25 m (< 2.5 m arming fuse!) MUST NOT detonate warhead"
    );

    // 2) Fly OG-7V FPV at >= 15 m east over NPCs and trigger detonation -> 60 fragments!
    {
        let world = s.dim_world();
        if let Some(mut tf) = world.get_mut::<Transform>(op_ent) {
            tf.translation = DVec3::new(0.0, ground_y, 14.0);
        }
    }
    s.ticks_all(1);
    let npc1 = s.spawn_npc(GlamDVec3::new(0.0, ground_y, 50.0), 0.0);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0; 3],
            look_dir: [0.0; 3],
            drone_id: ITEM_ID_FPV_QUAD_10.into(),
            battery_installed: true,
            payload_id: ITEM_ID_OG7V_WARHEAD.into(),
            fiber_spool: false,
        }),
    );
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 3,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 14.0],
            look_dir: [0.0, 0.15, 0.988],
            drone_id: ITEM_ID_FPV_QUAD_10.into(),
            battery_installed: true,
            payload_id: ITEM_ID_OG7V_WARHEAD.into(),
            fiber_spool: false,
        }),
    );
    let o_pkts = s.ticks_all(2);
    let og_id = decode_all_packets(&o_pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) => Some(u.uav_id),
            _ => None,
        })
        .expect("OG-7V FPV spawns");

    let mut armed_observed = false;
    let mut manual_detonated = false;
    let mut frag_count = 0_usize;
    for seq in 1..=60_u32 {
        let pos_now = s
            .dim_world()
            .resource::<UavRegistry>()
            .find_uav(og_id)
            .map(|u| u.pos());
        let Some(upos) = pos_now else {
            break;
        };
        let target_pos = GlamDVec3::new(0.0, ground_y + 1.2, 50.0);
        let dist_to_npc = upos.distance(target_pos);
        let near_npc = dist_to_npc < 2.25;
        let dz = (target_pos.z - upos.z) as f32;
        let dy = (target_pos.y - upos.y) as f32;
        let throttle = if dy < -0.5 { 0.02 } else { 0.14 };
        let pitch = if dy > 0.5 && dz > 3.0 { 0.35 } else { 0.95 };
        let flags = if armed_observed && near_npc {
            FPV_INPUT_FLAG_DETONATE_MANUAL
        } else {
            0
        };
        s.send_sector0(
            op_sess,
            &ClientMessage::FpvControlInput(FpvControlInputMsg {
                uav_id: og_id,
                seq,
                flight_mode: 0,
                throttle,
                pitch,
                roll: 0.0,
                yaw: 0.0,
                cam_tilt_deg: 25.0,
                flags,
            }),
        );
        let pkts = s.ticks_all(1);
        let msgs = decode_all_packets(&pkts);
        if let Some(st) = latest_uav_state(&msgs, og_id)
            && (st.flags & UAV_FLAG_WARHEAD_ARMED) != 0
        {
            armed_observed = true;
        }
        for m in &msgs {
            if let ServerMessage::UavDespawn(d) = m
                && d.uav_id == og_id
                && d.warhead_detonated
            {
                manual_detonated = true;
                frag_count = s
                    .dim_world()
                    .resource::<ActiveProjectiles>()
                    .0
                    .iter()
                    .filter(|p| p.is_fragment)
                    .count();
            }
        }
        if manual_detonated {
            break;
        }
    }
    assert!(armed_observed, "OG-7V FPV must arm past 15 m & 0.08 s");
    assert!(manual_detonated, "OG-7V FPV must detonate at target");
    assert!(
        frag_count >= 25,
        "low OG-7V detonation must keep above-ground fragments alive in tick 1, got {frag_count}"
    );
    s.ticks_all(4);
    assert!(
        s.npc_clone(npc1).is_dead(),
        "OG-7V detonation within 6 m must kill exposed NPC"
    );

    // 3) High-altitude (AGL >= 65 m) OG-7V airburst lets all 60 physical fragments survive tick 1!
    {
        let world = s.dim_world();
        if let Some(mut tf) = world.get_mut::<Transform>(op_ent) {
            tf.translation = DVec3::new(0.0, ground_y, 14.0);
        }
    }
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0; 3],
            look_dir: [0.0; 3],
            drone_id: ITEM_ID_FPV_QUAD_10.into(),
            battery_installed: true,
            payload_id: ITEM_ID_OG7V_WARHEAD.into(),
            fiber_spool: false,
        }),
    );
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 3,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 14.0],
            look_dir: [0.0, 0.25, 0.968],
            drone_id: ITEM_ID_FPV_QUAD_10.into(),
            battery_installed: true,
            payload_id: ITEM_ID_OG7V_WARHEAD.into(),
            fiber_spool: false,
        }),
    );
    let hi_pkts = s.ticks_all(2);
    let hi_id = decode_all_packets(&hi_pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) => Some(u.uav_id),
            _ => None,
        })
        .expect("High OG-7V FPV spawns");
    {
        let world = s.dim_world();
        let mut reg = world.resource_mut::<UavRegistry>();
        let u = reg.find_uav_mut(hi_id).unwrap();
        if let sector0_server::uav_plugin::UavFlightDynamics::Quad(q) = &mut u.dynamics {
            q.pos = GlamDVec3::new(0.0, ground_y + 68.0, 42.0);
            q.prev_pos = q.pos;
        }
    }
    s.ticks_all(6);
    s.send_sector0(
        op_sess,
        &ClientMessage::FpvControlInput(FpvControlInputMsg {
            uav_id: hi_id,
            seq: 99,
            flight_mode: 0,
            throttle: 0.0,
            pitch: 0.0,
            roll: 0.0,
            yaw: 0.0,
            cam_tilt_deg: 25.0,
            flags: FPV_INPUT_FLAG_DETONATE_MANUAL,
        }),
    );
    s.ticks_all(1);
    let hi_frags = s
        .dim_world()
        .resource::<ActiveProjectiles>()
        .0
        .iter()
        .filter(|p| p.is_fragment)
        .count();
    assert!(
        hi_frags >= 55,
        "OG-7V spherical airburst at 68 m AGL must spawn ~60 physical fragments, got {hi_frags}"
    );
}

#[test]
fn mavic_3t_airburst_f1_hedp_engine_penetration_ew_drop_block_rth_recover_and_s0_uav() {
    let mut s = TestServer::start(false);
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_op_anchor, op_sess) = s.join_player_facing(
        OP_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 0.0),
        0.0,
        0.0,
    );
    let (_ally_anchor, _ally_sess) =
        s.join_player_facing(ALLY_UUID, "Ally", DVec3::new(4.0, ground_y, 0.0), 0.0, 0.0);
    let op_ent = s.player_entity(op_sess);

    assert!(s.give_item_count(op_ent, ITEM_ID_MAVIC_3T, 2, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_MAVIC_RC, 1, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_UAV_BATTERY, 2, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_F1_FRAG_GRENADE, 1, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_HEDP_DROP_MUN, 1, None));

    // Also test `/s0 uav give vog_17_drop 2` grants 2 drops!
    s.send_command(op_sess, "s0 uav give vog_17_drop 2");
    s.ticks_all(2);
    assert_eq!(s.count_item_anywhere(op_ent, ITEM_ID_VOG_17_DROP), 2);

    // 1) Configure Mavic with F-1 frag grenade & launch -> hover at 70.0 m AGL over NPC trench!
    let trench_npc = s.spawn_npc(GlamDVec3::new(20.0, ground_y, -80.0), 0.0);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0; 3],
            look_dir: [0.0; 3],
            drone_id: ITEM_ID_MAVIC_3T.into(),
            battery_installed: true,
            payload_id: ITEM_ID_F1_FRAG_GRENADE.into(),
            fiber_spool: false,
        }),
    );
    s.ticks_all(2);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 3,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            drone_id: ITEM_ID_MAVIC_3T.into(),
            battery_installed: true,
            payload_id: ITEM_ID_F1_FRAG_GRENADE.into(),
            fiber_spool: false,
        }),
    );
    let m1_pkts = s.ticks_all(2);
    let mavic1_id = decode_all_packets(&m1_pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) => Some(u.uav_id),
            _ => None,
        })
        .expect("Mavic 3T spawns with F-1");

    // Position Mavic squarely over NPC at +70.0 m AGL with zero velocity & verify telemetry AGL.
    {
        let world = s.dim_world();
        let mut reg = world.resource_mut::<UavRegistry>();
        let m = reg.find_uav_mut(mavic1_id).unwrap();
        if let sector0_server::uav_plugin::UavFlightDynamics::Quad(q) = &mut m.dynamics {
            q.pos = GlamDVec3::new(20.0, ground_y + 70.0, -80.0);
            q.prev_pos = q.pos;
            q.vel = GlamDVec3::ZERO;
        }
    }
    let tel_pkts = s.ticks_all(3);
    let m_tel = decode_packets_for(&tel_pkts, op_sess)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::FpvLinkTelemetry(t) if t.uav_id == mavic1_id => Some(t),
            _ => None,
        })
        .next_back()
        .expect("Mavic 10 Hz FpvLinkTelemetry");
    assert!(
        (m_tel.agl_altitude_m - 70.0).abs() <= 1.0 && m_tel.drop_fall_time_s > 3.0,
        "Mavic telemetry must measure ~70 m AGL and compute drop_fall_time_s, got {:?}",
        m_tel
    );

    // Block drop test when link_q < 0.25 (spawn enemy EW right next to Mavic temporarily to check drop gate).
    let ew_veh = s.spawn_vehicle(
        "t55am",
        GlamDVec3::new(20.0, ground_y + 68.0, -80.0),
        0.0,
        TEAM_ENEMY,
    );
    s.ticks_all(1);
    s.mount_enemy_jammer_on_vehicle(ew_veh);
    // Stabilize link_q down below 0.25.
    s.ticks_all(12);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavPayloadDrop(UavPayloadDropMsg {
            uav_id: mavic1_id,
            slot_index: 0,
        }),
    );
    let blocked_drop_msgs = decode_all_packets(&s.ticks_all(2));
    assert!(
        blocked_drop_msgs
            .iter()
            .all(|m| !matches!(m, ServerMessage::UavDropProjectile(_))),
        "UavPayloadDrop MUST be blocked when link_q < 0.25!"
    );

    // Remove the artificial jammer vehicle so link recovers >= 0.25, then drop F-1 from 70 m AGL!
    {
        let world = s.dim_world();
        let ent = *world.resource::<VehicleIndex>().0.get(&ew_veh).unwrap();
        world.resource_mut::<VehicleIndex>().0.remove(&ew_veh);
        world.despawn(ent);
    }
    s.ticks_all(15);

    // Snap back cleanly to exact 70.0 m hover & release F-1 cup grenade.
    {
        let world = s.dim_world();
        let mut reg = world.resource_mut::<UavRegistry>();
        let m = reg.find_uav_mut(mavic1_id).unwrap();
        if let sector0_server::uav_plugin::UavFlightDynamics::Quad(q) = &mut m.dynamics {
            q.pos = GlamDVec3::new(20.0, ground_y + 70.0, -80.0);
            q.prev_pos = q.pos;
            q.vel = GlamDVec3::ZERO;
        }
    }
    let proj_before_f1 = s.dim_world().resource_mut::<NextIds>().alloc_projectile();
    s.send_sector0(
        op_sess,
        &ClientMessage::UavPayloadDrop(UavPayloadDropMsg {
            uav_id: mavic1_id,
            slot_index: 0,
        }),
    );
    let mut release_msg: Option<UavDropProjectileMsg> = None;
    let mut airburst_msg: Option<UavDropProjectileMsg> = None;
    let mut airburst_frags = 0_usize;
    for _ in 0..90 {
        for m in decode_all_packets(&s.ticks_all(1)) {
            if let ServerMessage::UavDropProjectile(dp) = m
                && dp.source_uav_id == mavic1_id
            {
                match dp.event_kind {
                    0 => release_msg = Some(dp),
                    2 => {
                        airburst_msg = Some(dp);
                        airburst_frags = s
                            .dim_world()
                            .resource::<ActiveProjectiles>()
                            .0
                            .iter()
                            .filter(|p| p.is_fragment)
                            .count();
                    }
                    _ => {}
                }
            }
        }
        if airburst_msg.is_some() {
            break;
        }
    }
    let proj_after_f1 = s.dim_world().resource_mut::<NextIds>().alloc_projectile();
    let rel = release_msg.expect("UavPayloadDrop emits Released event");
    assert!((rel.remaining_fuze_s - 3.8).abs() < 0.2);
    let burst =
        airburst_msg.expect("F-1 dropped from 70 m AGL must emit AirburstDetonate (kind=2)");
    let burst_agl = burst.pos[1] - ground_y;
    assert!(
        (2.0..=6.0).contains(&burst_agl),
        "F-1 airburst from 70 m AGL must occur 2..=6 m above ground, got {burst_agl:.2} m"
    );
    assert_eq!(
        proj_after_f1 - proj_before_f1 - 1,
        110,
        "F-1 airburst must emit exactly 110 physical fragments"
    );
    assert!(
        airburst_frags >= 36,
        "F-1 airburst at 2..6 m AGL must keep upper-hemisphere fragments airborne in tick 1, got {airburst_frags}"
    );
    s.ticks_all(6);
    let trench_state = s.npc_clone(trench_npc);
    assert!(
        trench_state.medical.total_hp() < 440.0 && trench_state.posture != NpcPosture::Standing,
        "Overhead F-1 airburst 2..6 m AGL must wound/knock down or kill trench NPC below, got hp={} posture={:?}",
        trench_state.medical.total_hp(),
        trench_state.posture
    );

    // 2) Exit first Mavic & test 2nd Mavic dropping hedp_drop_mun onto Abrams engine deck!
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0; 3],
            look_dir: [0.0; 3],
            drone_id: ITEM_ID_MAVIC_3T.into(),
            battery_installed: true,
            payload_id: ITEM_ID_HEDP_DROP_MUN.into(),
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
            drone_id: ITEM_ID_MAVIC_3T.into(),
            battery_installed: true,
            payload_id: ITEM_ID_HEDP_DROP_MUN.into(),
            fiber_spool: false,
        }),
    );
    let m2_pkts = s.ticks_all(2);
    let mavic2_id = decode_all_packets(&m2_pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) => Some(u.uav_id),
            _ => None,
        })
        .expect("Mavic #2 spawns with HEDP");

    let target_abrams = s.spawn_vehicle(
        "m1a2_sepv3_abrams",
        GlamDVec3::new(-20.0, ground_y, -40.0),
        0.0,
        TEAM_ENEMY,
    );
    s.ticks_all(2);
    let engine_before = s
        .vehicle_clone(target_abrams)
        .damage
        .find_module("engine")
        .unwrap()
        .hp;
    // Hover 18 m directly over Abrams hull_engine_deck_plate (z_offset = +3.25 -> z = -36.75), toggle Nadir!
    {
        let world = s.dim_world();
        let mut reg = world.resource_mut::<UavRegistry>();
        let m = reg.find_uav_mut(mavic2_id).unwrap();
        if let sector0_server::uav_plugin::UavFlightDynamics::Quad(q) = &mut m.dynamics {
            q.pos = GlamDVec3::new(-20.0, ground_y + 18.0, -36.75);
            q.prev_pos = q.pos;
            q.vel = GlamDVec3::ZERO;
        }
    }
    s.send_sector0(
        op_sess,
        &ClientMessage::UavGimbalControl(UavGimbalControlMsg {
            uav_id: mavic2_id,
            gimbal_yaw_rad: 0.0,
            gimbal_pitch_rad: 0.0,
            zoom_index: 1,
            sensor_mode: 2, // FLIR
            action: 2,      // ToggleNadir (-90 deg)
        }),
    );
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavPayloadDrop(UavPayloadDropMsg {
            uav_id: mavic2_id,
            slot_index: 0,
        }),
    );
    let hedp_msgs = decode_all_packets(&s.ticks_all(50));
    assert!(
        hedp_msgs
            .iter()
            .any(|m| matches!(m, ServerMessage::XRayHit(x) if x.target_vehicle_id == target_abrams && x.impact_kind == ImpactKind::Penetration)),
        "hedp_drop_mun (58 mm HEAT) must penetrate Abrams engine deck roof"
    );
    let v_after = s.vehicle_clone(target_abrams);
    let engine_after = v_after.damage.find_module("engine").unwrap().hp;
    assert!(
        engine_after < engine_before || v_after.damage.fuel_fire_active,
        "hedp_drop_mun penetrating engine deck must damage engine or ignite MTO fire"
    );

    // 3) 2x vog_17_drop, RTH & RecoverUav returns mavic_3t + uav_battery + remaining vog_17_drop!
    // Put 2nd Mavic gently onto ground right beside operator & test RecoverUav.
    {
        let world = s.dim_world();
        let mut reg = world.resource_mut::<UavRegistry>();
        let m = reg.find_uav_mut(mavic2_id).unwrap();
        if let sector0_server::uav_plugin::UavFlightDynamics::Quad(q) = &mut m.dynamics {
            q.pos = GlamDVec3::new(0.8, ground_y + 0.05, 0.0);
            q.prev_pos = q.pos;
            q.vel = GlamDVec3::ZERO;
        }
    }
    let before_mavic_count = s.count_item_anywhere(op_ent, ITEM_ID_MAVIC_3T);
    let before_bat_count = s.count_item_anywhere(op_ent, ITEM_ID_UAV_BATTERY);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 4, // RecoverUav
            target_uav_id: mavic2_id,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [1.0, 0.0, 0.0],
            drone_id: String::new(),
            battery_installed: false,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    let rec_msgs = decode_all_packets(&s.ticks_all(2));
    assert!(
        rec_msgs.iter().any(|m| matches!(
            m,
            ServerMessage::UavDespawn(d) if d.uav_id == mavic2_id && d.reason == 5
        )),
        "RecoverUav must emit UavDespawn reason=5 (Recovered)"
    );
    assert_eq!(
        s.count_item_anywhere(op_ent, ITEM_ID_MAVIC_3T),
        before_mavic_count + 1
    );
    assert_eq!(
        s.count_item_anywhere(op_ent, ITEM_ID_UAV_BATTERY),
        before_bat_count + 1
    );

    // Configure & drop 2x vog_17_drop (verify remaining_drops 2 -> 1 -> 0).
    let mut cfg = PreppedDroneLoadouts::default();
    let _ = &mut cfg; // resource exists
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0; 3],
            look_dir: [0.0; 3],
            drone_id: ITEM_ID_MAVIC_3T.into(),
            battery_installed: true,
            payload_id: ITEM_ID_VOG_17_DROP.into(),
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
            drone_id: ITEM_ID_MAVIC_3T.into(),
            battery_installed: true,
            payload_id: ITEM_ID_VOG_17_DROP.into(),
            fiber_spool: false,
        }),
    );
    let m3_id = decode_all_packets(&s.ticks_all(2))
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) => Some(u.uav_id),
            _ => None,
        })
        .expect("Mavic #3 spawns with 2x vog_17_drop");
    assert_eq!(
        s.dim_world()
            .resource::<UavRegistry>()
            .find_uav(m3_id)
            .unwrap()
            .remaining_drops,
        2
    );
    s.send_sector0(
        op_sess,
        &ClientMessage::UavPayloadDrop(UavPayloadDropMsg {
            uav_id: m3_id,
            slot_index: 0,
        }),
    );
    s.ticks_all(1);
    assert_eq!(
        s.dim_world()
            .resource::<UavRegistry>()
            .find_uav(m3_id)
            .unwrap()
            .remaining_drops,
        1
    );
    // Request RTH flag on Mavic #3 -> enters FailsafeRthOrHover toward home_pos!
    s.send_sector0(
        op_sess,
        &ClientMessage::FpvControlInput(FpvControlInputMsg {
            uav_id: m3_id,
            seq: 1,
            flight_mode: 2,
            throttle: 0.0,
            pitch: 0.0,
            roll: 0.0,
            yaw: 0.0,
            cam_tilt_deg: -25.0,
            flags: FPV_INPUT_FLAG_RTH_REQUEST,
        }),
    );
    s.ticks_all(2);
    assert_eq!(
        s.dim_world()
            .resource::<UavRegistry>()
            .find_uav(m3_id)
            .unwrap()
            .phase(),
        UavFlightPhase::FailsafeRthOrHover
    );

    // 4) `/s0 uav spawn_launcher lancet`, `/s0 uav strike 0 -40 120`, `/s0 uav status`!
    let launchers_before = s.dim_world().resource::<UavRegistry>().launchers.len();
    s.send_command(op_sess, "s0 uav spawn_launcher lancet");
    s.ticks_all(2);
    assert_eq!(
        s.dim_world().resource::<UavRegistry>().launchers.len(),
        launchers_before + 1
    );

    let active_before = s.dim_world().resource::<UavRegistry>().active_uavs.len();
    s.send_command(op_sess, "s0 uav strike 0 -40 120");
    s.ticks_all(2);
    assert_eq!(
        s.dim_world().resource::<UavRegistry>().active_uavs.len(),
        active_before + 1
    );
    s.send_command(op_sess, "s0 uav status");
    s.ticks_all(1);

    // 5) Full-inventory safety: configuring battery attach then detaching with 0 free slots must NOT lose the battery!
    assert!(s.give_item_count(op_ent, ITEM_ID_MAVIC_3T, 1, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_UAV_BATTERY, 1, None));
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0; 3],
            look_dir: [0.0; 3],
            drone_id: ITEM_ID_MAVIC_3T.into(),
            battery_installed: true,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    s.ticks_all(2);
    s.fill_all_main_slots_with_radio(op_ent);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0; 3],
            look_dir: [0.0; 3],
            drone_id: ITEM_ID_MAVIC_3T.into(),
            battery_installed: false,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    s.ticks_all(2);
    let kept_bat = s
        .dim_world()
        .resource::<PreppedDroneLoadouts>()
        .0
        .get(&op_ent)
        .is_some_and(|c| c.battery_installed);
    assert!(
        kept_bat,
        "Full inventory must block detaching battery so item is never destroyed!"
    );
}

#[test]
fn operator_damage_death_and_vehicle_entry_force_exit_mavic_hovers_fpv_falls() {
    let mut s = TestServer::start(false);
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_op_anchor, op_sess) = s.join_player_facing(
        OP_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 0.0),
        0.0,
        0.0,
    );
    let op_ent = s.player_entity(op_sess);
    assert!(s.give_item_count(op_ent, ITEM_ID_MAVIC_3T, 1, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_MAVIC_RC, 1, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_FPV_QUAD_10, 1, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_FPV_CONTROLLER, 1, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_FPV_GOGGLES, 1, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_UAV_BATTERY, 2, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_PG7VL_WARHEAD, 1, None));

    let abrams_id = s.spawn_vehicle(
        "m1a2_sepv3_abrams",
        GlamDVec3::new(0.0, ground_y, 5.0),
        0.0,
        TEAM_FRIENDLY,
    );
    s.ticks_all(1);

    // 1) Launch Mavic 3T & climb to ~28 m AGL.
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0; 3],
            look_dir: [0.0; 3],
            drone_id: ITEM_ID_MAVIC_3T.into(),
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
            drone_id: ITEM_ID_MAVIC_3T.into(),
            battery_installed: true,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    let mavic_id = decode_all_packets(&s.ticks_all(2))
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) => Some(u.uav_id),
            _ => None,
        })
        .expect("Mavic spawns");
    for seq in 1..=35_u32 {
        s.send_sector0(
            op_sess,
            &ClientMessage::FpvControlInput(FpvControlInputMsg {
                uav_id: mavic_id,
                seq,
                flight_mode: 2,
                throttle: 1.0,
                pitch: 0.4,
                roll: 0.0,
                yaw: 0.0,
                cam_tilt_deg: -25.0,
                flags: 0,
            }),
        );
        s.ticks_all(1);
    }

    // Inflict non-fatal medical damage on operator -> forced exit, Mavic enters/keeps safe ManualHoverRecon!
    s.dim_world()
        .write_message(PlayerMedicalDamageEvent::simple(
            op_ent,
            BodyZone::LeftArm,
            14.0,
            DamageCause::Ballistic,
            [0.0; 3],
        ));
    let dmg_msgs = decode_all_packets(&s.ticks_all(2));
    assert!(
        dmg_msgs
            .iter()
            .any(|m| matches!(m, ServerMessage::FpvLinkTelemetry(t) if t.uav_id == 0)),
        "Operator damage must force detach camera with FpvLinkTelemetry(uav_id=0)"
    );
    assert!(
        s.dim_world()
            .entity(op_ent)
            .get::<UavCameraStreamActive>()
            .is_none()
    );
    let alt_on_detach = s
        .dim_world()
        .resource::<UavRegistry>()
        .find_uav(mavic_id)
        .unwrap()
        .pos()
        .y;
    s.ticks_all(30);
    {
        let world = s.dim_world();
        let m = world.resource::<UavRegistry>().find_uav(mavic_id).unwrap();
        assert_eq!(m.phase(), UavFlightPhase::ManualHoverRecon);
        assert_eq!(m.operator_live, None);
        assert!(
            (m.pos().y - alt_on_detach).abs() < 2.0,
            "Detached Mavic must safely hover in place without plummeting: before={alt_on_detach:.2}, after={:.2}",
            m.pos().y
        );
    }

    // Re-enter Mavic feed & verify vehicle boarding also forces exit cleanly.
    s.send_sector0(
        op_sess,
        &ClientMessage::UavCameraSwitch(sector0_protocol::messages::UavCameraSwitchMsg {
            action: 0,
            uav_id: mavic_id,
        }),
    );
    s.ticks_all(2);
    s.send_sector0(
        op_sess,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: abrams_id,
            seat_id: "driver_main".into(),
        }),
    );
    let seat_msgs = decode_all_packets(&s.ticks_all(2));
    assert!(
        seat_msgs
            .iter()
            .any(|m| matches!(m, ServerMessage::FpvLinkTelemetry(t) if t.uav_id == 0)),
        "Entering vehicle seat must force detach Mavic live camera"
    );

    // Exit vehicle seat & launch fpv_quad_10.
    s.send_sector0(
        op_sess,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Exit,
            vehicle_id: abrams_id,
            seat_id: "driver_main".into(),
        }),
    );
    s.ticks_all(2);
    let op_exit_pos = s.dim_world().get::<Transform>(op_ent).unwrap().translation;

    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0; 3],
            look_dir: [0.0; 3],
            drone_id: ITEM_ID_FPV_QUAD_10.into(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.into(),
            fiber_spool: false,
        }),
    );
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 3,
            target_uav_id: 0,
            eye_pos: [op_exit_pos.x, op_exit_pos.y + 1.62, op_exit_pos.z],
            look_dir: [0.0, 0.2, -0.98],
            drone_id: ITEM_ID_FPV_QUAD_10.into(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.into(),
            fiber_spool: false,
        }),
    );
    let fpv_id = decode_all_packets(&s.ticks_all(2))
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) => Some(u.uav_id),
            _ => None,
        })
        .expect("FPV spawns");

    for seq in 1..=35_u32 {
        s.send_sector0(
            op_sess,
            &ClientMessage::FpvControlInput(FpvControlInputMsg {
                uav_id: fpv_id,
                seq,
                flight_mode: 0,
                throttle: 0.9,
                pitch: 0.7,
                roll: 0.0,
                yaw: 0.0,
                cam_tilt_deg: 25.0,
                flags: 0,
            }),
        );
        s.ticks_all(1);
    }

    // Incapacitate / kill operator while flying FPV -> forced exit, FPV drops ballistically (rpm=0)!
    s.dim_world()
        .write_message(PlayerMedicalDamageEvent::simple(
            op_ent,
            BodyZone::Thorax,
            90.0,
            DamageCause::Ballistic,
            [0.0; 3],
        ));
    let down_msgs = decode_all_packets(&s.ticks_all(2));
    assert!(
        down_msgs
            .iter()
            .any(|m| matches!(m, ServerMessage::FpvLinkTelemetry(t) if t.uav_id == 0)),
        "Incapacitated/dead operator must force detach FPV camera"
    );
    assert!(
        down_msgs.iter().all(|m| match m {
            ServerMessage::UavStateBatch(b) => b
                .entries
                .iter()
                .find(|e| e.uav_id == fpv_id)
                .is_none_or(|e| {
                    e.flight_phase == UavFlightPhase::FailsafeRthOrHover
                        && (e.flags & UAV_FLAG_OPERATOR_LIVE) == 0
                        && e.prop_rpm == 0.0
                }),
            _ => true,
        }),
        "FPV quad without live operator control must cut motors and lose control ballistically"
    );
    // Let gravity pull it down into crash.
    s.ticks_all(80);
    assert!(
        s.dim_world()
            .resource::<UavRegistry>()
            .find_uav(fpv_id)
            .is_none(),
        "Uncontrolled falling FPV quad must impact ground"
    );
}

#[test]
fn same_tick_configure_loadout_burst_conserves_partial_stacks_without_duplication() {
    let mut s = TestServer::start(false);
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_op_anchor, op_sess) = s.join_player_facing(
        OP_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 0.0),
        0.0,
        0.0,
    );
    let op_ent = s.player_entity(op_sess);

    // Give 3x vog_17_drop (max_stack=2 -> prepped 2 leaves partial stack S0(count=1) in slot!),
    // plus 1x mavic_3t, 1x mavic_rc, 1x uav_battery, 1x f1_frag_grenade.
    assert!(s.give_item_count(op_ent, ITEM_ID_MAVIC_3T, 1, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_MAVIC_RC, 1, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_UAV_BATTERY, 1, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_VOG_17_DROP, 3, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_F1_FRAG_GRENADE, 1, None));

    // Attach 2x vog_17_drop + 1x battery first so a partial stack S0(count=1) remains in inventory.
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0; 3],
            look_dir: [0.0; 3],
            drone_id: ITEM_ID_MAVIC_3T.into(),
            battery_installed: true,
            payload_id: ITEM_ID_VOG_17_DROP.into(),
            fiber_spool: false,
        }),
    );
    s.ticks_all(2);
    assert_eq!(s.count_item_anywhere(op_ent, ITEM_ID_VOG_17_DROP), 1);
    assert_eq!(s.count_item_anywhere(op_ent, ITEM_ID_UAV_BATTERY), 0);

    // Same-tick burst BEFORE Commands flush:
    // 1) Swap payload -> f1_frag_grenade + detach battery (merges onto partial stack S0 + places new stack).
    // 2) Immediately re-swap back -> vog_17_drop + attach battery (would double-consume unretired S0 if bugged!).
    // 3) Clear everything back into inventory.
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0; 3],
            look_dir: [0.0; 3],
            drone_id: ITEM_ID_MAVIC_3T.into(),
            battery_installed: false,
            payload_id: ITEM_ID_F1_FRAG_GRENADE.into(),
            fiber_spool: false,
        }),
    );
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0; 3],
            look_dir: [0.0; 3],
            drone_id: ITEM_ID_MAVIC_3T.into(),
            battery_installed: true,
            payload_id: ITEM_ID_VOG_17_DROP.into(),
            fiber_spool: false,
        }),
    );
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0; 3],
            look_dir: [0.0; 3],
            drone_id: String::new(),
            battery_installed: false,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    s.ticks_all(3);

    // Exact item conservation across every item class (0 duplication, 0 loss).
    assert_eq!(s.count_item_anywhere(op_ent, ITEM_ID_MAVIC_3T), 1);
    assert_eq!(s.count_item_anywhere(op_ent, ITEM_ID_MAVIC_RC), 1);
    assert_eq!(s.count_item_anywhere(op_ent, ITEM_ID_UAV_BATTERY), 1);
    assert_eq!(s.count_item_anywhere(op_ent, ITEM_ID_VOG_17_DROP), 3);
    assert_eq!(s.count_item_anywhere(op_ent, ITEM_ID_F1_FRAG_GRENADE), 1);

    // Verify re-configure + immediate same-tick launch also conserves exact counts!
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0; 3],
            look_dir: [0.0; 3],
            drone_id: ITEM_ID_MAVIC_3T.into(),
            battery_installed: true,
            payload_id: ITEM_ID_VOG_17_DROP.into(),
            fiber_spool: false,
        }),
    );
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 3,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            drone_id: ITEM_ID_MAVIC_3T.into(),
            battery_installed: true,
            payload_id: ITEM_ID_VOG_17_DROP.into(),
            fiber_spool: false,
        }),
    );
    let pkts = s.ticks_all(3);
    assert!(
        decode_all_packets(&pkts)
            .iter()
            .any(|m| matches!(m, ServerMessage::UavSpawn(u) if u.spec_id == ITEM_ID_MAVIC_3T))
    );
    assert_eq!(s.count_item_anywhere(op_ent, ITEM_ID_MAVIC_3T), 0);
    assert_eq!(s.count_item_anywhere(op_ent, ITEM_ID_UAV_BATTERY), 0);
    assert_eq!(s.count_item_anywhere(op_ent, ITEM_ID_VOG_17_DROP), 1);
}

#[test]
fn proving_ground_qa_ew_lane_leaves_target_abrams_mavic_hedp_strike_unjammed() {
    let mut s = TestServer::start(true);
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_op_anchor, op_sess) = s.join_player_facing(
        OP_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 12.0),
        0.0,
        0.0,
    );
    let op_ent = s.player_entity(op_sess);
    assert!(s.give_item_count(op_ent, ITEM_ID_MAVIC_3T, 1, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_MAVIC_RC, 1, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_UAV_BATTERY, 1, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_HEDP_DROP_MUN, 1, None));

    let target_id = s
        .dim_world()
        .resource::<ProvingGroundState>()
        .target_vehicle_id
        .expect("proving ground spawns target_vehicle_id");
    let target_engine_before = s
        .vehicle_clone(target_id)
        .damage
        .modules
        .iter()
        .find(|m| m.id == "engine")
        .unwrap()
        .hp;

    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0; 3],
            look_dir: [0.0; 3],
            drone_id: ITEM_ID_MAVIC_3T.into(),
            battery_installed: true,
            payload_id: ITEM_ID_HEDP_DROP_MUN.into(),
            fiber_spool: false,
        }),
    );
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 3,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 12.0],
            look_dir: [0.0, 0.0, -1.0],
            drone_id: ITEM_ID_MAVIC_3T.into(),
            battery_installed: true,
            payload_id: ITEM_ID_HEDP_DROP_MUN.into(),
            fiber_spool: false,
        }),
    );
    let mavic_id = decode_all_packets(&s.ticks_all(2))
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) => Some(u.uav_id),
            _ => None,
        })
        .expect("Mavic spawns with QA EW enabled");

    // Position Mavic cleanly over TARGET_ABRAMS_SPAWN ([0, -60, -40], yaw=FRAC_PI_2 -> engine deck +3.25 along +X).
    let target_v = s.vehicle_clone(target_id);
    let target_pos = target_v.chassis.pos;
    let deck_offset =
        glam::Quat::from_rotation_y(target_v.chassis.yaw_rad) * Vec3::new(0.0, 0.0, 3.25);
    {
        let world = s.dim_world();
        let mut reg = world.resource_mut::<UavRegistry>();
        let m = reg.find_uav_mut(mavic_id).unwrap();
        if let UavFlightDynamics::Quad(q) = &mut m.dynamics {
            q.pos = GlamDVec3::new(
                target_pos.x + f64::from(deck_offset.x),
                ground_y + 20.0,
                target_pos.z + f64::from(deck_offset.z),
            );
            q.prev_pos = q.pos;
            q.vel = GlamDVec3::ZERO;
        }
    }
    let pkts_tel = s.ticks_all(6);
    let tel = decode_packets_for(&pkts_tel, op_sess)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::FpvLinkTelemetry(t) if t.uav_id == mavic_id => Some(t),
            _ => None,
        })
        .next_back()
        .expect("telemetry emitted over TARGET_ABRAMS_SPAWN");
    assert!(
        tel.link_q >= 0.70,
        "Mavic over TARGET_ABRAMS_SPAWN must remain well clear of QA EW dome (link_q >= 0.70), got {}",
        tel.link_q
    );

    s.send_sector0(
        op_sess,
        &ClientMessage::UavPayloadDrop(UavPayloadDropMsg {
            uav_id: mavic_id,
            slot_index: 0,
        }),
    );
    let mut dropped = false;
    for _ in 0..80 {
        let msgs = decode_all_packets(&s.ticks_all(1));
        if msgs.iter().any(|m| {
            matches!(m, ServerMessage::UavDropProjectile(dp) if dp.source_uav_id == mavic_id && dp.event_kind == 1)
        }) {
            dropped = true;
            break;
        }
    }
    assert!(
        dropped,
        "HEDP drop over TARGET_ABRAMS_SPAWN must release & detonate cleanly"
    );
    let target_engine_after = s
        .vehicle_clone(target_id)
        .damage
        .modules
        .iter()
        .find(|m| m.id == "engine")
        .unwrap()
        .hp;
    assert!(
        target_engine_after < target_engine_before,
        "HEDP dropped on TARGET_ABRAMS_SPAWN must penetrate 45 mm engine deck: before={target_engine_before}, after={target_engine_after}"
    );
}

#[test]
fn fiber_tether_elevated_overflight_ignores_tracks_while_1800m_and_wall_corner_bend_snap() {
    let mut s = TestServer::start(false);
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_op_anchor, op_sess) = s.join_player_facing(
        OP_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 0.0),
        0.0,
        0.0,
    );
    let op_ent = s.player_entity(op_sess);
    assert!(s.give_item_count(op_ent, ITEM_ID_FPV_QUAD_10, 4, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_FPV_CONTROLLER, 1, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_FPV_GOGGLES, 1, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_UAV_BATTERY, 4, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_PG7VL_WARHEAD, 4, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_FIBER_SPOOL_MODULE, 4, None));

    // A) Elevated diagonal tether overflying a fast-moving tank below MUST NOT snap!
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0; 3],
            look_dir: [0.0; 3],
            drone_id: ITEM_ID_FPV_QUAD_10.into(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.into(),
            fiber_spool: true,
        }),
    );
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 3,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.45, -0.893],
            drone_id: ITEM_ID_FPV_QUAD_10.into(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.into(),
            fiber_spool: true,
        }),
    );
    let elev_id = decode_all_packets(&s.ticks_all(2))
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) => Some(u.uav_id),
            _ => None,
        })
        .expect("Elevated Fiber FPV spawns");

    // Climb diagonally to (0, ground_y + 20, -45) while launch node stays on ground at (0, ground_y, 0).
    for seq in 1..=35_u32 {
        s.send_sector0(
            op_sess,
            &ClientMessage::FpvControlInput(FpvControlInputMsg {
                uav_id: elev_id,
                seq,
                flight_mode: 0,
                throttle: 0.75,
                pitch: 0.9,
                roll: 0.0,
                yaw: 0.0,
                cam_tilt_deg: 25.0,
                flags: 0,
            }),
        );
        s.ticks_all(1);
    }
    // Pin an elevated span whose root sits at ground level far behind (-10) while elevated span passes
    // +14 m directly over a fast-moving tank at (0, ground_y, -28).
    {
        let world = s.dim_world();
        let mut reg = world.resource_mut::<UavRegistry>();
        let u = reg.find_uav_mut(elev_id).unwrap();
        if let UavFlightDynamics::Quad(q) = &mut u.dynamics {
            q.pos = GlamDVec3::new(0.0, ground_y + 22.0, -45.0);
            q.prev_pos = q.pos;
        }
        if let Some(track) = u.fiber_track.as_mut() {
            track.nodes = vec![
                [0.0, (ground_y + 0.02) as f32, 0.0],
                [0.0, (ground_y + 14.0) as f32, -28.0],
            ];
        }
    }
    let tank_under_id = s.spawn_vehicle(
        "m1a2_sepv3_abrams",
        GlamDVec3::new(-4.0, ground_y, -28.0),
        0.0,
        TEAM_ENEMY,
    );
    s.ticks_all(2);
    {
        let world = s.dim_world();
        let ent = *world
            .resource::<VehicleIndex>()
            .0
            .get(&tank_under_id)
            .unwrap();
        let mut v = world.get_mut::<Vehicle>(ent).unwrap();
        v.chassis.pos.x = 0.0;
        v.chassis.vel = GlamDVec3::new(8.0, 0.0, 0.0);
    }
    let over_msgs = decode_all_packets(&s.ticks_all(2));
    assert!(
        over_msgs
            .iter()
            .all(|m| !matches!(m, ServerMessage::FiberFilamentSync(f) if f.uav_id == elev_id && f.snapped)),
        "Elevated diagonal fiber span (+14..+22 m above moving tank) MUST NOT snap!"
    );
    assert!(
        !s.dim_world()
            .resource::<UavRegistry>()
            .find_uav(elev_id)
            .unwrap()
            .fiber_track
            .as_ref()
            .unwrap()
            .snapped
    );

    // Cleanly abort/despawn elevated UAV slot via manual ground smash.
    {
        let world = s.dim_world();
        let idx = world
            .resource::<UavRegistry>()
            .active_uavs
            .iter()
            .position(|u| u.uav_id == elev_id)
            .unwrap();
        world
            .resource_mut::<UavRegistry>()
            .active_uavs
            .swap_remove(idx);
    }

    // B) Flat open-field low-AGL 180-deg turn MUST NOT falsify wall corner bend snap!
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0; 3],
            look_dir: [0.0; 3],
            drone_id: ITEM_ID_FPV_QUAD_10.into(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.into(),
            fiber_spool: true,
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
            drone_id: ITEM_ID_FPV_QUAD_10.into(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.into(),
            fiber_spool: true,
        }),
    );
    let flat_id = decode_all_packets(&s.ticks_all(2))
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) => Some(u.uav_id),
            _ => None,
        })
        .expect("Open-field Fiber FPV spawns");
    for seq in 1..=35_u32 {
        s.send_sector0(
            op_sess,
            &ClientMessage::FpvControlInput(FpvControlInputMsg {
                uav_id: flat_id,
                seq,
                flight_mode: 0,
                throttle: 0.05,
                pitch: 1.0,
                roll: 0.0,
                yaw: 0.0,
                cam_tilt_deg: 25.0,
                flags: 0,
            }),
        );
        s.ticks_all(1);
    }
    // Reverse 180 deg across open flat ground at >15 m/s for 0.9 s -> no solid wall => NOT snapped!
    for seq in 36..=54_u32 {
        s.send_sector0(
            op_sess,
            &ClientMessage::FpvControlInput(FpvControlInputMsg {
                uav_id: flat_id,
                seq,
                flight_mode: 0,
                throttle: 0.05,
                pitch: -1.0,
                roll: 0.0,
                yaw: 0.0,
                cam_tilt_deg: 25.0,
                flags: 0,
            }),
        );
        s.ticks_all(1);
    }
    assert!(
        !s.dim_world()
            .resource::<UavRegistry>()
            .find_uav(flat_id)
            .unwrap()
            .fiber_track
            .as_ref()
            .unwrap()
            .snapped,
        "180-deg turn over flat open ground MUST NOT falsely trigger sharp-bend snag!"
    );

    // C) Build a solid brick wall corner at (-26..-25, -60..=-55, -34..-33) (clear of all proving
    // ground fences/tanks), fly north beside it along x = -24.0 at ~2.2 m AGL, hook West around
    // the corner, then whip South at > 14 m/s past 14 m node drops -> MUST snap after 0.6 s!
    for by in GROUND_SURFACE_Y..=(GROUND_SURFACE_Y + 5) {
        s.set_block(-26, by, -34, "minecraft:bricks");
        s.set_block(-25, by, -34, "minecraft:bricks");
        s.set_block(-26, by, -33, "minecraft:bricks");
    }
    s.ticks_all(2);

    {
        let world = s.dim_world();
        let idx = world
            .resource::<UavRegistry>()
            .active_uavs
            .iter()
            .position(|u| u.uav_id == flat_id)
            .unwrap();
        world
            .resource_mut::<UavRegistry>()
            .active_uavs
            .swap_remove(idx);
        if let Some(mut tf) = world.get_mut::<Transform>(op_ent) {
            tf.translation = DVec3::new(-23.4, ground_y, 0.0);
        }
    }
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0; 3],
            look_dir: [0.0; 3],
            drone_id: ITEM_ID_FPV_QUAD_10.into(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.into(),
            fiber_spool: true,
        }),
    );
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 3,
            target_uav_id: 0,
            eye_pos: [-23.4, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.08, -0.996],
            drone_id: ITEM_ID_FPV_QUAD_10.into(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.into(),
            fiber_spool: true,
        }),
    );
    let corner_id = decode_all_packets(&s.ticks_all(2))
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) => Some(u.uav_id),
            _ => None,
        })
        .expect("Corner Fiber FPV spawns");

    // Fly north past z = -34.2 right beside the brick wall corner (x ≈ -24.0, y ≈ ground_y + 2.2).
    for seq in 1..=60_u32 {
        let upos = {
            let world = s.dim_world();
            world
                .resource::<UavRegistry>()
                .find_uav(corner_id)
                .map(|u| u.pos())
        };
        let Some(p) = upos else {
            panic!("Corner FPV crashed unexpectedly on north approach at seq={seq}");
        };
        let thr = ((ground_y + 2.2 - p.y) as f32 * 0.45).clamp(-0.3, 0.7);
        s.send_sector0(
            op_sess,
            &ClientMessage::FpvControlInput(FpvControlInputMsg {
                uav_id: corner_id,
                seq,
                flight_mode: 0,
                throttle: thr,
                pitch: 1.0,
                roll: 0.0,
                yaw: 0.0,
                cam_tilt_deg: 25.0,
                flags: 0,
            }),
        );
        s.ticks_all(1);
        if p.z <= -34.6 {
            break;
        }
    }
    // Hook West (-X) around the brick corner (-26..-25, -34..-33) to x <= -26.8, then pull South (+Z)
    // at > 14 m/s so the tether bends >= 165 deg around the wall corner and snaps after 0.6 s!
    let mut corner_snapped = false;
    for seq in 61..=200_u32 {
        let upos = s
            .dim_world()
            .resource::<UavRegistry>()
            .find_uav(corner_id)
            .map(|u| u.pos());
        let Some(p) = upos else {
            break;
        };
        let thr = ((ground_y + 2.2 - p.y) as f32 * 0.45).clamp(-0.3, 0.7);
        let (pitch, roll) = if p.x > -26.0 {
            (-0.2, -0.8)
        } else {
            (-1.0, 0.0)
        };
        s.send_sector0(
            op_sess,
            &ClientMessage::FpvControlInput(FpvControlInputMsg {
                uav_id: corner_id,
                seq,
                flight_mode: 0,
                throttle: thr,
                pitch,
                roll,
                yaw: 0.0,
                cam_tilt_deg: 25.0,
                flags: 0,
            }),
        );
        for m in decode_all_packets(&s.ticks_all(1)) {
            if let ServerMessage::FiberFilamentSync(f) = m
                && f.uav_id == corner_id
                && f.snapped
            {
                corner_snapped = true;
            }
        }
        if corner_snapped {
            break;
        }
    }
    assert!(
        corner_snapped,
        "Sustained 180-deg turn >14 m/s for 0.6 s around brick wall corner must snap fiber!"
    );

    // D) 1800 m spool exhaustion snap -> immediate link_q=0.0, FiberFilamentSync(snapped=true), motors cut!
    {
        let world = s.dim_world();
        if let Some(mut tf) = world.get_mut::<Transform>(op_ent) {
            tf.translation = DVec3::new(-40.0, ground_y, 0.0);
        }
    }
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0; 3],
            look_dir: [0.0; 3],
            drone_id: ITEM_ID_FPV_QUAD_10.into(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.into(),
            fiber_spool: true,
        }),
    );
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 3,
            target_uav_id: 0,
            eye_pos: [-40.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.25, -0.968],
            drone_id: ITEM_ID_FPV_QUAD_10.into(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.into(),
            fiber_spool: true,
        }),
    );
    let len_id = decode_all_packets(&s.ticks_all(2))
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) => Some(u.uav_id),
            _ => None,
        })
        .expect("Length-limit Fiber FPV spawns");
    {
        let world = s.dim_world();
        let mut reg = world.resource_mut::<UavRegistry>();
        let u = reg.find_uav_mut(len_id).unwrap();
        if let UavFlightDynamics::Quad(q) = &mut u.dynamics {
            q.pos = GlamDVec3::new(-40.0, ground_y + 12.0, -30.0);
            q.fiber_used_m = 1799.2;
        }
    }
    let mut len_snapped = false;
    let mut len_rpm_zero = false;
    for seq in 1..=12_u32 {
        s.send_sector0(
            op_sess,
            &ClientMessage::FpvControlInput(FpvControlInputMsg {
                uav_id: len_id,
                seq,
                flight_mode: 0,
                throttle: 0.05,
                pitch: 1.0,
                roll: 0.0,
                yaw: 0.0,
                cam_tilt_deg: 25.0,
                flags: 0,
            }),
        );
        let msgs = decode_all_packets(&s.ticks_all(1));
        if msgs.iter().any(
            |m| matches!(m, ServerMessage::FiberFilamentSync(f) if f.uav_id == len_id && f.snapped),
        ) {
            len_snapped = true;
        }
        if let Some(st) = latest_uav_state(&msgs, len_id)
            && st.flight_phase == UavFlightPhase::FailsafeRthOrHover
            && st.prop_rpm == 0.0
        {
            len_rpm_zero = true;
        }
        if len_snapped && len_rpm_zero {
            break;
        }
    }
    assert!(len_snapped, "Crossing 1800 m spool must snap fiber tether");
    assert!(
        len_rpm_zero,
        "1800 m snap must cut FPV motors to FailsafeRthOrHover"
    );
}

#[test]
fn mavic_autonomous_rth_descends_to_recoverable_agl_and_recovers_without_manual_descent() {
    let mut s = TestServer::start(false);
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_op_anchor, op_sess) = s.join_player_facing(
        OP_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 0.0),
        0.0,
        0.0,
    );
    let op_ent = s.player_entity(op_sess);
    assert!(s.give_item_count(op_ent, ITEM_ID_MAVIC_3T, 1, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_MAVIC_RC, 1, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_UAV_BATTERY, 1, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_VOG_17_DROP, 2, None));

    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0; 3],
            look_dir: [0.0; 3],
            drone_id: ITEM_ID_MAVIC_3T.into(),
            battery_installed: true,
            payload_id: ITEM_ID_VOG_17_DROP.into(),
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
            drone_id: ITEM_ID_MAVIC_3T.into(),
            battery_installed: true,
            payload_id: ITEM_ID_VOG_17_DROP.into(),
            fiber_spool: false,
        }),
    );
    let mavic_id = decode_all_packets(&s.ticks_all(2))
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) => Some(u.uav_id),
            _ => None,
        })
        .expect("Mavic spawns for full autonomous RTH -> RecoverUav test");

    // Place Mavic away from home (~35 m out, +28 m AGL) and engage RTH ONLY (no manual descent!).
    {
        let world = s.dim_world();
        let mut reg = world.resource_mut::<UavRegistry>();
        let m = reg.find_uav_mut(mavic_id).unwrap();
        if let UavFlightDynamics::Quad(q) = &mut m.dynamics {
            q.pos = GlamDVec3::new(0.0, ground_y + 28.0, -35.0);
            q.prev_pos = q.pos;
        }
    }
    s.send_sector0(
        op_sess,
        &ClientMessage::FpvControlInput(FpvControlInputMsg {
            uav_id: mavic_id,
            seq: 1,
            flight_mode: 2,
            throttle: 0.0,
            pitch: 0.0,
            roll: 0.0,
            yaw: 0.0,
            cam_tilt_deg: -25.0,
            flags: FPV_INPUT_FLAG_RTH_REQUEST,
        }),
    );

    // Zero manual input after RTH: let autonomous RTH climb, transit home, and descend <= 2.5 m AGL!
    let mut arrived_low_enough = false;
    for _ in 0..550 {
        s.ticks_all(1);
        let world = s.dim_world();
        let m = world.resource::<UavRegistry>().find_uav(mavic_id).unwrap();
        if let UavFlightDynamics::Quad(q) = &m.dynamics {
            let horiz =
                GlamDVec3::new(q.pos.x - q.home_pos.x, 0.0, q.pos.z - q.home_pos.z).length();
            let agl = q.pos.y - ground_y;
            let spd = q.vel.length();
            if horiz < 2.5 && agl <= 2.48 && spd < 1.5 {
                arrived_low_enough = true;
                break;
            }
        }
    }
    assert!(
        arrived_low_enough,
        "Autonomous Mavic RTH must descend safely to <= 2.2 m AGL (< 2.5 m RecoverUav ceiling) over home!"
    );

    // Recover immediately with ZERO manual descent inputs!
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 4, // RecoverUav
            target_uav_id: mavic_id,
            eye_pos: [0.0; 3],
            look_dir: [0.0; 3],
            drone_id: String::new(),
            battery_installed: false,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    let rec_msgs = decode_all_packets(&s.ticks_all(2));
    assert!(
        rec_msgs.iter().any(
            |m| matches!(m, ServerMessage::UavDespawn(d) if d.uav_id == mavic_id && d.reason == 5)
        ),
        "RecoverUav after autonomous RTH landing must emit UavDespawn(reason=5)"
    );
    assert_eq!(s.count_item_anywhere(op_ent, ITEM_ID_MAVIC_3T), 1);
    assert_eq!(s.count_item_anywhere(op_ent, ITEM_ID_UAV_BATTERY), 1);
    assert_eq!(s.count_item_anywhere(op_ent, ITEM_ID_VOG_17_DROP), 2);
}

#[test]
fn aa_hit_destroying_fpv_quad_and_mavic_hitboxes_kills_motors_snaps_fiber_and_falls_to_despawn() {
    let mut s = TestServer::start(false);
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_op_anchor, op_sess) = s.join_player_facing(
        OP_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 0.0),
        0.0,
        0.0,
    );
    let op_ent = s.player_entity(op_sess);
    assert!(s.give_item_count(op_ent, ITEM_ID_FPV_QUAD_10, 1, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_FPV_CONTROLLER, 1, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_FPV_GOGGLES, 1, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_MAVIC_3T, 1, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_MAVIC_RC, 1, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_UAV_BATTERY, 2, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_FIBER_SPOOL_MODULE, 1, None));
    assert!(s.give_item_count(op_ent, ITEM_ID_PG7VL_WARHEAD, 1, None));

    // 1) Launch fiber-optic fpv_quad_10 and hover high at +30 m AGL.
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0; 3],
            look_dir: [0.0; 3],
            drone_id: ITEM_ID_FPV_QUAD_10.into(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.into(),
            fiber_spool: true,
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
            drone_id: ITEM_ID_FPV_QUAD_10.into(),
            battery_installed: true,
            payload_id: ITEM_ID_PG7VL_WARHEAD.into(),
            fiber_spool: true,
        }),
    );
    let fpv_id = decode_all_packets(&s.ticks_all(2))
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) => Some(u.uav_id),
            _ => None,
        })
        .expect("fiber fpv_quad_10 spawns");
    {
        let world = s.dim_world();
        let mut reg = world.resource_mut::<UavRegistry>();
        let u = reg.find_uav_mut(fpv_id).unwrap();
        if let UavFlightDynamics::Quad(q) = &mut u.dynamics {
            q.pos = GlamDVec3::new(0.0, ground_y + 30.0, -25.0);
            q.prev_pos = q.pos;
            q.vel = GlamDVec3::ZERO;
        }
    }

    // Shoot `frame` hitbox (12 HP) with 12.7 mm AA bullet (32 dmg -> HP hits 0).
    let fpv_frame_center = {
        let world = s.dim_world();
        let reg = world.resource::<UavRegistry>();
        let cat = world.resource::<UavCatalog>();
        let u = reg.find_uav(fpv_id).unwrap();
        let spec = cat.get_uav("fpv_quad_10").unwrap();
        let zi = u.hit_zones.iter().position(|z| z.id == "frame").unwrap();
        u.world_hitbox_obb(zi, spec.units_per_meter).unwrap().0
    };
    s.spawn_bullet(
        12.7,
        fpv_frame_center - GlamDVec3::Y * 4.0,
        GlamDVec3::Y,
        850.0,
        TEAM_ENEMY,
    );
    let fpv_kill_msgs = decode_all_packets(&s.ticks_all(2));
    assert!(
        fpv_kill_msgs.iter().any(
            |m| matches!(m, ServerMessage::FiberFilamentSync(f) if f.uav_id == fpv_id && f.snapped)
        ),
        "EngineKillSpiral on fiber fpv_quad_10 must immediately emit FiberFilamentSync(snapped=true)"
    );
    assert!(
        fpv_kill_msgs.iter().any(
            |m| matches!(m, ServerMessage::FpvLinkTelemetry(t) if t.uav_id == fpv_id && t.link_q == 0.0)
        ),
        "EngineKillSpiral on fpv_quad_10 must immediately emit FpvLinkTelemetry(link_q=0.0)"
    );
    let fpv_st = latest_uav_state(&fpv_kill_msgs, fpv_id).expect("fpv state emitted");
    assert_eq!(fpv_st.prop_rpm, 0.0);
    assert_eq!(fpv_st.flight_phase, UavFlightPhase::BurningSpiral);
    assert_ne!(fpv_st.flags & UAV_FLAG_ENGINE_DAMAGED, 0);
    assert_ne!(fpv_st.flags & UAV_FLAG_EW_LOST_LINK, 0);

    let y_after_kill = {
        let world = s.dim_world();
        let reg = world.resource::<UavRegistry>();
        let u = reg.find_uav(fpv_id).unwrap();
        assert_eq!(u.link_q, 0.0);
        let UavFlightDynamics::Quad(q) = &u.dynamics else {
            panic!("expected quad dynamics");
        };
        assert_eq!(q.rotor_rpm, 0.0);
        assert_eq!(q.remaining_battery_s, 0.0);
        assert!(q.fiber_snapped);
        assert!(q.engine_damaged);
        q.pos.y
    };

    // Spam full climb throttle FpvControlInput: quad must NOT hold altitude and must fall to ground despawn + detach.
    let mut fpv_despawned = false;
    let mut fpv_detached_tel = false;
    for seq in 1..=120_u32 {
        s.send_sector0(
            op_sess,
            &ClientMessage::FpvControlInput(FpvControlInputMsg {
                uav_id: fpv_id,
                seq,
                flight_mode: 0,
                throttle: 1.0,
                pitch: 0.0,
                roll: 0.0,
                yaw: 0.0,
                cam_tilt_deg: 25.0,
                flags: 0,
            }),
        );
        let msgs = decode_all_packets(&s.ticks_all(1));
        if msgs
            .iter()
            .any(|m| matches!(m, ServerMessage::UavDespawn(d) if d.uav_id == fpv_id))
        {
            fpv_despawned = true;
        }
        if msgs
            .iter()
            .any(|m| matches!(m, ServerMessage::FpvLinkTelemetry(t) if t.uav_id == 0))
        {
            fpv_detached_tel = true;
        }
        if fpv_despawned {
            break;
        }
        let world = s.dim_world();
        if let Some(u) = world.resource::<UavRegistry>().find_uav(fpv_id)
            && let UavFlightDynamics::Quad(q) = &u.dynamics
        {
            assert_eq!(q.rotor_rpm, 0.0);
            assert!(
                q.pos.y < y_after_kill,
                "shot-down fpv_quad_10 must keep falling even under full climb input"
            );
        }
    }
    assert!(
        fpv_despawned,
        "shot-down fpv_quad_10 must fall ballistically to ground impact and despawn"
    );
    assert!(
        fpv_detached_tel,
        "camera must detach cleanly on killed fpv_quad_10 despawn"
    );

    // 2) Launch mavic_3t, hover at +25 m AGL, shoot `body` hitbox (10 HP) -> must NOT RTH/hover/soft-land!
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0; 3],
            look_dir: [0.0; 3],
            drone_id: ITEM_ID_MAVIC_3T.into(),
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
            drone_id: ITEM_ID_MAVIC_3T.into(),
            battery_installed: true,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    let mavic_id = decode_all_packets(&s.ticks_all(2))
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) if u.uav_id != fpv_id => Some(u.uav_id),
            _ => None,
        })
        .expect("mavic_3t spawns");
    {
        let world = s.dim_world();
        let mut reg = world.resource_mut::<UavRegistry>();
        let m = reg.find_uav_mut(mavic_id).unwrap();
        if let UavFlightDynamics::Quad(q) = &mut m.dynamics {
            q.pos = GlamDVec3::new(0.0, ground_y + 25.0, -30.0);
            q.prev_pos = q.pos;
            q.vel = GlamDVec3::ZERO;
        }
    }

    let mavic_body_center = {
        let world = s.dim_world();
        let reg = world.resource::<UavRegistry>();
        let cat = world.resource::<UavCatalog>();
        let m = reg.find_uav(mavic_id).unwrap();
        let spec = cat.get_uav("mavic_3t").unwrap();
        let zi = m.hit_zones.iter().position(|z| z.id == "body").unwrap();
        m.world_hitbox_obb(zi, spec.units_per_meter).unwrap().0
    };
    s.spawn_bullet(
        12.7,
        mavic_body_center - GlamDVec3::Y * 4.0,
        GlamDVec3::Y,
        850.0,
        TEAM_ENEMY,
    );
    let mav_kill_msgs = decode_all_packets(&s.ticks_all(2));
    let mav_st = latest_uav_state(&mav_kill_msgs, mavic_id).expect("mavic state emitted");
    assert_eq!(mav_st.prop_rpm, 0.0);
    assert_eq!(mav_st.flight_phase, UavFlightPhase::BurningSpiral);
    assert_ne!(mav_st.flags & UAV_FLAG_ENGINE_DAMAGED, 0);
    assert_ne!(mav_st.flags & UAV_FLAG_EW_LOST_LINK, 0);

    {
        let world = s.dim_world();
        let m = world.resource::<UavRegistry>().find_uav(mavic_id).unwrap();
        assert_eq!(m.link_q, 0.0);
        let UavFlightDynamics::Quad(q) = &m.dynamics else {
            panic!("expected quad dynamics");
        };
        assert_eq!(q.rotor_rpm, 0.0);
        assert_eq!(q.remaining_battery_s, 0.0);
        assert!(q.engine_damaged);
    }

    let mut mav_despawned = false;
    for seq in 1..=120_u32 {
        s.send_sector0(
            op_sess,
            &ClientMessage::FpvControlInput(FpvControlInputMsg {
                uav_id: mavic_id,
                seq,
                flight_mode: 2,
                throttle: 1.0,
                pitch: 0.0,
                roll: 0.0,
                yaw: 0.0,
                cam_tilt_deg: -25.0,
                flags: FPV_INPUT_FLAG_RTH_REQUEST,
            }),
        );
        let msgs = decode_all_packets(&s.ticks_all(1));
        if msgs
            .iter()
            .any(|m| matches!(m, ServerMessage::UavDespawn(d) if d.uav_id == mavic_id))
        {
            mav_despawned = true;
            break;
        }
    }
    assert!(
        mav_despawned,
        "shot-down mavic_3t must fall ballistically to ground impact and despawn without RTH/hover/soft-land"
    );
}

#[test]
fn shot_down_quads_physically_tumble_and_detonate_on_ground_only_when_carrying_ordnance() {
    let mut s = TestServer::start(false);
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_, op_sess) = s.join_player_facing(
        OP_UUID,
        "TumblePilot",
        DVec3::new(0.0, ground_y, 0.0),
        0.0,
        0.0,
    );
    let op = s.player_entity(op_sess);
    assert!(s.give_item_count(op, ITEM_ID_FPV_QUAD_10, 2, None));
    assert!(s.give_item_count(op, ITEM_ID_FPV_CONTROLLER, 1, None));
    assert!(s.give_item_count(op, ITEM_ID_FPV_GOGGLES, 1, None));
    assert!(s.give_item_count(op, ITEM_ID_MAVIC_3T, 1, None));
    assert!(s.give_item_count(op, ITEM_ID_MAVIC_RC, 1, None));
    assert!(s.give_item_count(op, ITEM_ID_UAV_BATTERY, 4, None));
    assert!(s.give_item_count(op, ITEM_ID_PG7VL_WARHEAD, 1, None));
    assert!(s.give_item_count(op, ITEM_ID_VOG_17_DROP, 2, None));

    // Helper: place quad, lift to +18 m AGL, shoot down, observe tumble rotation while falling and ground detonation.
    let run_case = |s: &mut TestServer,
                    drone_id: &str,
                    payload_id: &str,
                    hitbox_id: &str|
     -> (f32, sector0_protocol::UavDespawnMsg) {
        s.send_sector0(
            op_sess,
            &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
                action: 5,
                target_uav_id: 0,
                eye_pos: [0.0; 3],
                look_dir: [0.0; 3],
                drone_id: drone_id.into(),
                battery_installed: true,
                payload_id: payload_id.into(),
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
                drone_id: drone_id.into(),
                battery_installed: true,
                payload_id: payload_id.into(),
                fiber_spool: false,
            }),
        );
        let uav_id = decode_all_packets(&s.ticks_all(2))
            .into_iter()
            .find_map(|m| match m {
                ServerMessage::UavSpawn(u) => Some(u.uav_id),
                _ => None,
            })
            .expect("quad spawns");

        {
            let world = s.dim_world();
            let mut reg = world.resource_mut::<UavRegistry>();
            let u = reg.find_uav_mut(uav_id).unwrap();
            if let UavFlightDynamics::Quad(q) = &mut u.dynamics {
                q.grounded_idle = false;
                q.pos = GlamDVec3::new(0.0, ground_y + 18.0, -20.0);
                q.prev_pos = q.pos;
                q.vel = GlamDVec3::ZERO;
                q.warhead_armed = false; // Explicitly unarmed (close hover) to verify shot-down crash still detonates live ordnance.
            }
        }

        let hb_center = {
            let world = s.dim_world();
            let reg = world.resource::<UavRegistry>();
            let cat = world.resource::<UavCatalog>();
            let u = reg.find_uav(uav_id).unwrap();
            let spec = cat.get_uav(drone_id).unwrap();
            let zi = u.hit_zones.iter().position(|z| z.id == hitbox_id).unwrap();
            u.world_hitbox_obb(zi, spec.units_per_meter).unwrap().0
        };
        s.spawn_bullet(
            5.45,
            hb_center - GlamDVec3::Z * 4.0,
            GlamDVec3::Z,
            880.0,
            TEAM_ENEMY,
        );
        // Fire second rifle round to ensure 10-12 HP hitbox is destroyed by 5.45 small arms.
        s.spawn_bullet(
            5.45,
            hb_center - GlamDVec3::Z * 5.0,
            GlamDVec3::Z,
            880.0,
            TEAM_ENEMY,
        );
        s.ticks_all(1);

        let mut max_attitude_rad = 0.0_f32;
        let mut despawn = None;
        for _ in 0..100 {
            let msgs = decode_all_packets(&s.ticks_all(1));
            if let Some(st) = latest_uav_state(&msgs, uav_id) {
                let att = st.roll_rad.abs().max(st.pitch_rad.abs());
                max_attitude_rad = max_attitude_rad.max(att);
            }
            if let Some(d) = msgs.into_iter().find_map(|m| match m {
                ServerMessage::UavDespawn(d) if d.uav_id == uav_id => Some(d),
                _ => None,
            }) {
                despawn = Some(d);
                break;
            }
        }
        (
            max_attitude_rad,
            despawn.expect("shot-down quad must hit ground and despawn"),
        )
    };

    // 1) Loaded FPV (PG-7VL) -> tumbles wildly (> 0.6 rad tilt/roll) and DETONATES on ground crash!
    let (fpv_loaded_att, fpv_loaded_desp) =
        run_case(&mut s, ITEM_ID_FPV_QUAD_10, ITEM_ID_PG7VL_WARHEAD, "frame");
    assert!(
        fpv_loaded_att > 0.6,
        "shot-down loaded FPV must physically tumble while falling, max attitude={fpv_loaded_att}"
    );
    assert!(
        fpv_loaded_desp.warhead_detonated,
        "shot-down FPV carrying pg7vl_warhead must detonate on ground crash"
    );

    // 2) Unloaded FPV (no warhead) -> tumbles wildly and does NOT detonate!
    let (fpv_empty_att, fpv_empty_desp) = run_case(&mut s, ITEM_ID_FPV_QUAD_10, "", "frame");
    assert!(
        fpv_empty_att > 0.6,
        "shot-down empty FPV must physically tumble while falling, max attitude={fpv_empty_att}"
    );
    assert!(
        !fpv_empty_desp.warhead_detonated,
        "shot-down FPV without payload must NOT detonate on ground crash"
    );

    // 3) Loaded Mavic 3T (VOG-17 drops onboard) -> tumbles wildly and DETONATES on ground crash!
    let (mavic_loaded_att, mavic_loaded_desp) =
        run_case(&mut s, ITEM_ID_MAVIC_3T, ITEM_ID_VOG_17_DROP, "body");
    assert!(
        mavic_loaded_att > 0.6,
        "shot-down loaded Mavic 3T must physically tumble while falling, max attitude={mavic_loaded_att}"
    );
    assert!(
        mavic_loaded_desp.warhead_detonated,
        "shot-down Mavic 3T carrying remaining VOG-17 drops must detonate on ground crash"
    );
}
