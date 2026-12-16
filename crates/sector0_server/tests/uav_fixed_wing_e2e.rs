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
use mcrs_minecraft_protocol_game::serverbound::ServerboundPlayerLoaded;
use mcrs_minecraft_protocol_game::table::game_clientbound;
use mcrs_minecraft_registries::Resolver;
use mcrs_minecraft_resource::{ResourceKeyBuf, rl};
use mcrs_minecraft_simulation::BlockUpdateFlags;
use mcrs_minecraft_vanilla_inventory::{
    PlayerInventoryCommandsExt, VanillaInventoryPlugin, VanillaInventoryRequests,
};
use mcrs_voxel::{BlockPos, BlockStateId, LocalPos, SectionPos};
use sector0_data::ammo::{ShellDef, ShellKind};
use sector0_medical::{BodyZone, DamageCause, LifeState, PlayerMedicalState};
use sector0_protocol::messages::{
    BLAST_SOURCE_RATO_LAUNCH, BLAST_SOURCE_SHAHED_DETONATION, BlastWaveEventMsg, ClientMessage,
    EXT_FLAG_EW_JAMMER_MOUNTED, EwJammerMountActionMsg, FpvControlInputMsg, FuelFirePatchSyncMsg,
    SeatActionKind, SeatActionMsg, ServerMessage, SpotTargetRequestMsg, StrategicViewCenterMsg,
    TacticalMapSnapshotMsg, UAV_FLAG_ENGINE_DAMAGED, UAV_FLAG_ON_FIRE, UAV_FLAG_OPERATOR_LIVE,
    UAV_FLAG_OPTICAL_LOCK, UAV_FLAG_RATO_ATTACHED, UAV_FLAG_WING_LEFT_DESTROYED,
    UavCameraSwitchMsg, UavCommandMsg, UavDespawnMsg, UavEquipmentActionMsg, UavFlightPhase,
    UavGimbalControlMsg, UavLaunchOrderMsg, UavLauncherInteractMsg, UavWaypointEntry,
};
use sector0_protocol::{decode_server, encode_client};
use sector0_server::Sector0ServerPlugin;
use sector0_server::ballistics_plugin::{ActiveProjectiles, PendingProjectileSpawn};
use sector0_server::destruct_plugin::{ActiveFuelFirePatches, ExplosionRequest};
use sector0_server::equipment_items::{
    EquipmentRequestSource, ITEM_ID_EW_JAMMER_DOME, ITEM_ID_LANCET_3, ITEM_ID_LANCET_3_CATAPULT,
    ITEM_ID_RQ20_PUMA, ITEM_ID_SHAHED_136, ITEM_ID_SHAHED_LAUNCHER_RAIL, ITEM_ID_TACTICAL_RADIO,
    give_equipment_item_with_count, place_equipment_in_slot, player_has_item_anywhere,
};
use sector0_server::intel_plugin::{
    TEAM_ENEMY, TEAM_FRIENDLY, TacticalIntelState, UNIT_KIND_EW_JAMMER, UNIT_KIND_LOITERING_UAV,
    UNIT_KIND_RECON_UAV,
};
use sector0_server::medical_plugin::{PlayerMedical, PlayerMedicalDamageEvent};
use sector0_server::npc_plugin::{RagdollNpc, spawn_ragdoll_npc};
use sector0_server::proving_ground::GROUND_SURFACE_Y;
use sector0_server::uav_plugin::{
    UAV_FLAG_GIMBAL_DESTROYED, UavCameraStreamActive, UavCatalog, UavRegistry,
    uav_laser_spotter_id,
};
use sector0_server::vehicle_plugin::{
    NextIds, SmokeCloudEntry, SmokeClouds, StrategicCameraView, Vehicle, VehicleCatalog,
    VehicleIndex, spawn_vehicle_with_team,
};

const OP_UUID: Uuid = Uuid::from_u128(0x000F_6001_0001);
const ALLY_UUID: Uuid = Uuid::from_u128(0x000F_6001_0002);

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
        server.load_flat_columns(-3..=3, -13..=3);
        server.load_flat_columns(-1..=1, -25..=-22);
        server.load_flat_columns(10..=12, -65..=-63);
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

    fn disconnect_player(&mut self, anchor: Entity, session: PlayerSession) {
        let sent = self
            .app
            .world_mut()
            .resource_mut::<DimInputs>()
            .send_control(self.dim, ToDim::Despawn(InboundPlayerDespawn { session }));
        assert!(sent);
        self.app.world_mut().despawn(anchor);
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

    fn give_item(&mut self, player: Entity, item_id: &str, slot: Option<u8>) -> bool {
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
                        1,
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

    fn select_slot(&mut self, player: Entity, slot: u8) {
        let world = self.dim_world();
        world.commands().entity(player).select_slot(slot);
        world.flush();
        self.ticks_all(1);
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

    fn uav_nose_angle_deg(&mut self, uav_id: u32, aim_point: GlamDVec3) -> Option<(f64, f64)> {
        let world = self.dim_world();
        let uav = world.resource::<UavRegistry>().find_uav(uav_id)?;
        let y = f64::from(uav.yaw_rad());
        let p = f64::from(uav.pitch_rad());
        let nose_dir = GlamDVec3::new(-y.sin() * p.cos(), p.sin(), -y.cos() * p.cos());
        let to_t = aim_point - uav.pos();
        let dist = to_t.length();
        if dist <= 1e-3 {
            return None;
        }
        let deg = nose_dir
            .dot(to_t / dist)
            .clamp(-1.0, 1.0)
            .acos()
            .to_degrees();
        Some((dist, deg))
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

#[test]
fn shahed_launcher_rato_mission_loiter_dive_and_45kg_strike() {
    let mut s = TestServer::start();
    {
        let world = s.dim_world();
        let cat = world.resource::<UavCatalog>();
        assert_eq!(cat.uav_ids().len(), 5, "all 5 .uav.json specs must load");
        assert_eq!(
            cat.launcher_ids().len(),
            2,
            "both .launcher.json specs must load"
        );
        assert_eq!(
            cat.ordnance_ids().len(),
            7,
            "all 7 .ordnance.json specs must load"
        );
    }

    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_anchor, op_sess) = s.join_player_facing(
        OP_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 0.0),
        0.0,
        0.0,
    );
    let op_ent = s.player_entity(op_sess);
    // Note: slot 0 is auto-granted tactical_radio on player spawn.
    assert!(s.give_item(op_ent, ITEM_ID_SHAHED_LAUNCHER_RAIL, Some(1)));
    s.select_slot(op_ent, 1);

    // Block forward clearance 4 m ahead -> PlaceLauncher must fail and NOT consume item.
    for by in GROUND_SURFACE_Y..=(GROUND_SURFACE_Y + 2) {
        s.set_block(0, by, -6, "minecraft:stone");
    }
    s.ticks_all(2);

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
    let pkts = s.ticks_all(2);
    assert!(
        decode_all_packets(&pkts)
            .iter()
            .all(|m| !matches!(m, ServerMessage::UavLauncherState(_))),
        "obstructed forward corridor must reject launcher placement"
    );
    assert!(s.has_item_anywhere(op_ent, ITEM_ID_SHAHED_LAUNCHER_RAIL));

    // Clear obstruction and place cleanly.
    for by in GROUND_SURFACE_Y..=(GROUND_SURFACE_Y + 2) {
        s.set_block(0, by, -6, "minecraft:air");
    }
    s.ticks_all(2);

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
    let pkts = s.ticks_all(2);
    let launcher_state = decode_all_packets(&pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavLauncherState(ls) => Some(ls),
            _ => None,
        })
        .expect("clean PlaceLauncher emits UavLauncherState");
    assert_eq!(launcher_state.spec_id, "shahed_launcher_rail");
    assert_eq!(launcher_state.state, 3);
    assert_eq!(launcher_state.reserve_drones, 0);
    assert!(!s.has_item_anywhere(op_ent, ITEM_ID_SHAHED_LAUNCHER_RAIL));

    // Load a standalone Shahed-136 item into the empty rail (6.0 s field reload).
    assert!(s.give_item(op_ent, ITEM_ID_SHAHED_136, None));
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
            launcher_id: launcher_state.launcher_id,
            action: 2,
            target_yaw_rad: 0.0,
        }),
    );
    s.ticks_all(125);

    // Spawn an NPC directly in the RATO rear backblast cone (4.5 m behind launcher).
    let launcher_pos = GlamDVec3::from_array(launcher_state.pos);
    let back_npc = s.spawn_npc(launcher_pos + GlamDVec3::new(0.0, 0.0, 4.5), 0.0);

    // Spawn enemy Msta-S target beyond WP1..WP2 for 45 kg terminal strike.
    let target_pos = GlamDVec3::new(0.0, ground_y, -380.0);
    let enemy_spg = s.spawn_vehicle("msta_s_2s19m2", target_pos, 0.0, TEAM_ENEMY);

    // Issue mission: WP1 (-120) -> WP2 (-260) -> LoiterOrbit around target_pos.
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLaunchOrder(UavLaunchOrderMsg {
            launcher_id: launcher_state.launcher_id,
            uav_spec_id: "shahed_136".into(),
            terminal_mode: 1,
            default_cruise_alt_m: 120.0,
            dive_angle_deg: 48.0,
            orbit_radius_m: 120.0,
            waypoints: vec![
                UavWaypointEntry {
                    x: 0.0,
                    z: -120.0,
                    cruise_alt_m: 120.0,
                },
                UavWaypointEntry {
                    x: 0.0,
                    z: -260.0,
                    cruise_alt_m: 120.0,
                },
            ],
            target_pos: target_pos.to_array(),
        }),
    );

    let launch_pkts = s.ticks_all(3);
    let launch_msgs = decode_all_packets(&launch_pkts);
    let spawn_msg = launch_msgs
        .iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) => Some(u.clone()),
            _ => None,
        })
        .expect("UavLaunchOrder emits UavSpawn");
    assert_eq!(spawn_msg.spec_id, "shahed_136");
    assert_ne!(spawn_msg.flags & UAV_FLAG_RATO_ATTACHED, 0);

    assert!(
        launch_msgs
            .iter()
            .any(|m| matches!(m, ServerMessage::BackblastEvent(_))),
        "Shahed RATO launch must emit BackblastEvent"
    );
    assert!(
        launch_msgs.iter().any(|m| matches!(
            m,
            ServerMessage::BlastWaveEvent(bw) if bw.source_kind == BLAST_SOURCE_RATO_LAUNCH
        )),
        "Shahed RATO launch must emit BlastWaveEvent with BLAST_SOURCE_RATO_LAUNCH"
    );
    let npc_after_bb = s.npc_clone(back_npc);
    assert!(
        npc_after_bb.is_dead() || npc_after_bb.medical.total_hp() < 440.0,
        "soldier standing in RATO backblast cone must take damage"
    );

    // Advance until RATO detaches and Shahed enters LoiterOrbit.
    let mut saw_rato_dropped = false;
    let mut entered_orbit = false;
    for _ in 0..450 {
        let pkts = s.ticks_all(1);
        for m in decode_all_packets(&pkts) {
            if let ServerMessage::UavStateBatch(batch) = m
                && let Some(entry) = batch.entries.iter().find(|e| e.uav_id == spawn_msg.uav_id)
            {
                if entry.flight_phase != UavFlightPhase::RatoBoost
                    && (entry.flags & UAV_FLAG_RATO_ATTACHED) == 0
                {
                    saw_rato_dropped = true;
                }
                if entry.flight_phase == UavFlightPhase::LoiterOrbit {
                    entered_orbit = true;
                }
            }
        }
        if entered_orbit {
            break;
        }
    }
    assert!(saw_rato_dropped, "RATO booster must detach after 0.45 s");
    assert!(
        entered_orbit,
        "Shahed must navigate WP1..WP2 into LoiterOrbit"
    );

    // Command DiveNow and run until 45 kg impact detonation.
    s.send_sector0(
        op_sess,
        &ClientMessage::UavCommand(UavCommandMsg {
            uav_id: spawn_msg.uav_id,
            action: 0,
            new_target_pos: None,
        }),
    );

    let mut saw_dive = false;
    let mut despawn: Option<UavDespawnMsg> = None;
    let mut blast_wave: Option<BlastWaveEventMsg> = None;
    let mut fuel_patches: Option<FuelFirePatchSyncMsg> = None;
    for _ in 0..450 {
        let pkts = s.ticks_all(1);
        for m in decode_all_packets(&pkts) {
            match m {
                ServerMessage::UavStateBatch(batch) => {
                    if let Some(entry) = batch.entries.iter().find(|e| e.uav_id == spawn_msg.uav_id)
                        && entry.flight_phase == UavFlightPhase::TerminalDive
                    {
                        saw_dive = true;
                    }
                }
                ServerMessage::UavDespawn(d) if d.uav_id == spawn_msg.uav_id => {
                    despawn = Some(d);
                }
                ServerMessage::BlastWaveEvent(bw)
                    if bw.source_kind == BLAST_SOURCE_SHAHED_DETONATION =>
                {
                    blast_wave = Some(bw);
                }
                ServerMessage::FuelFirePatchSync(ff) if !ff.patches.is_empty() => {
                    fuel_patches = Some(ff);
                }
                _ => {}
            }
        }
        if despawn.is_some() && blast_wave.is_some() {
            break;
        }
    }
    assert!(
        saw_dive,
        "UavCommand(DiveNow) must transition Shahed into TerminalDive"
    );
    let d = despawn.expect("Shahed must detonate at target");
    assert_eq!(d.reason, 0, "impact detonation reason=0");
    assert!(d.warhead_detonated);
    let bw = blast_wave.expect("45 kg BlastWaveEvent must be emitted");
    assert!((bw.tnt_eq_kg - 45.0).abs() < 1.0);
    let ff = fuel_patches.expect("Shahed must spawn FuelFirePatch patches");
    assert!((4..=7).contains(&ff.patches.len()));

    let spg_after = s.vehicle_clone(enemy_spg);
    let impact_miss_m = GlamDVec3::from_array(d.pos).distance(target_pos);
    assert!(
        spg_after.damage.knocked_out,
        "45 kg Shahed strike must destroy lightly armored SPG (impact miss {impact_miss_m:.2} m at {:?})",
        d.pos
    );

    let world = s.dim_world();
    assert!(!world.resource::<ActiveFuelFirePatches>().patches.is_empty());
}

#[test]
fn shahed_aa_hitboxes_airburst_warhead_and_burning_spiral() {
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
    assert!(s.give_item(op_ent, ITEM_ID_SHAHED_LAUNCHER_RAIL, Some(1)));
    assert!(s.give_item(op_ent, ITEM_ID_SHAHED_136, None));
    assert!(s.give_item(op_ent, ITEM_ID_SHAHED_136, None));
    assert!(s.give_item(op_ent, ITEM_ID_SHAHED_136, None));
    s.select_slot(op_ent, 1);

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
    let pkts = s.ticks_all(2);
    let launcher_id = decode_all_packets(&pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavLauncherState(ls) => Some(ls.launcher_id),
            _ => None,
        })
        .unwrap();

    // Load Shahed #1 from player inventory (6.0 s) and launch into cruise.
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
            launcher_id,
            action: 2,
            target_yaw_rad: 0.0,
        }),
    );
    s.ticks_all(125);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLaunchOrder(UavLaunchOrderMsg {
            launcher_id,
            uav_spec_id: "shahed_136".into(),
            terminal_mode: 1,
            default_cruise_alt_m: 60.0,
            dive_angle_deg: 48.0,
            orbit_radius_m: 120.0,
            waypoints: Vec::new(),
            target_pos: [0.0, ground_y, -500.0],
        }),
    );
    let pkts = s.ticks_all(25);
    let uav1_id = decode_all_packets(&pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) => Some(u.uav_id),
            _ => None,
        })
        .unwrap();

    // Compute exact predicted post-step world center of `warhead_nose` and shoot 2x 12.7 mm
    // rounds HEAD-ON into it (from in front of nose at -Z toward +Z so they strike warhead_nose
    // before fuselage_fuel; compensating +vel * 0.05 for the UAV's FixedUpdate climb before projectiles step).
    let (nose_target, uav1_vel) = {
        let world = s.dim_world();
        let reg = world.resource::<UavRegistry>();
        let cat = world.resource::<UavCatalog>();
        let uav = reg.find_uav(uav1_id).unwrap();
        let spec = cat.get_uav("shahed_136").unwrap();
        let zone_idx = uav
            .hit_zones
            .iter()
            .position(|z| z.id == "warhead_nose")
            .unwrap();
        (
            uav.world_hitbox_obb(zone_idx, spec.units_per_meter)
                .unwrap()
                .0,
            uav.vel(),
        )
    };
    let predicted_nose = nose_target + uav1_vel * 0.05;
    let head_on_dir = GlamDVec3::Z;
    s.spawn_bullet(
        12.7,
        predicted_nose - head_on_dir * 6.0 + GlamDVec3::X * 0.02,
        head_on_dir,
        850.0,
        TEAM_ENEMY,
    );
    s.spawn_bullet(
        12.7,
        predicted_nose - head_on_dir * 8.0 - GlamDVec3::X * 0.02,
        head_on_dir,
        850.0,
        TEAM_ENEMY,
    );

    let aa_pkts = s.ticks_all(1);
    let aa_msgs = decode_all_packets(&aa_pkts);
    let airburst = aa_msgs
        .iter()
        .find_map(|m| match m {
            ServerMessage::UavDespawn(d) if d.uav_id == uav1_id => Some(*d),
            _ => None,
        })
        .expect("2x 12.7 mm hits to warhead_nose must trigger AirburstWarheadHit");
    assert_eq!(airburst.reason, 1, "AirburstWarheadHit reason=1");
    assert!(airburst.warhead_detonated);
    let frag_count = {
        let world = s.dim_world();
        world
            .resource::<ActiveProjectiles>()
            .0
            .iter()
            .filter(|p| p.is_fragment && p.state.alive)
            .count()
    };
    assert!(
        frag_count >= 90,
        "airburst Shahed warhead must spawn ~96 physical fragments, got {frag_count}"
    );

    // Reload launcher (fast-forward or Interact Reload) and launch Shahed #2 for wing break test.
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
            launcher_id,
            action: 2,
            target_yaw_rad: 0.0,
        }),
    );
    // 14.0 s reload = 280 ticks.
    s.ticks_all(285);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLaunchOrder(UavLaunchOrderMsg {
            launcher_id,
            uav_spec_id: "shahed_136".into(),
            terminal_mode: 1,
            default_cruise_alt_m: 60.0,
            dive_angle_deg: 48.0,
            orbit_radius_m: 120.0,
            waypoints: Vec::new(),
            target_pos: [0.0, ground_y, -500.0],
        }),
    );
    let pkts = s.ticks_all(25);
    let uav2_id = decode_all_packets(&pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) => Some(u.uav_id),
            _ => None,
        })
        .unwrap();

    let (wing_target, uav2_vel) = {
        let world = s.dim_world();
        let reg = world.resource::<UavRegistry>();
        let cat = world.resource::<UavCatalog>();
        let uav = reg.find_uav(uav2_id).unwrap();
        let spec = cat.get_uav("shahed_136").unwrap();
        let zone_idx = uav
            .hit_zones
            .iter()
            .position(|z| z.id == "wing_left")
            .unwrap();
        (
            uav.world_hitbox_obb(zone_idx, spec.units_per_meter)
                .unwrap()
                .0,
            uav.vel(),
        )
    };
    let predicted_wing = wing_target + uav2_vel * 0.05;
    s.spawn_bullet(
        12.7,
        predicted_wing + GlamDVec3::Y * 8.0,
        GlamDVec3::NEG_Y,
        850.0,
        TEAM_ENEMY,
    );
    s.spawn_bullet(
        12.7,
        predicted_wing + GlamDVec3::Y * 10.0,
        GlamDVec3::NEG_Y,
        850.0,
        TEAM_ENEMY,
    );

    let wing_pkts = s.ticks_all(2);
    let wing_entry = decode_all_packets(&wing_pkts)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::UavStateBatch(b) => b.entries.into_iter().find(|e| e.uav_id == uav2_id),
            _ => None,
        })
        .next_back()
        .expect("damaged wing Shahed remains active in BurningSpiral");
    assert_eq!(wing_entry.flight_phase, UavFlightPhase::BurningSpiral);
    assert_ne!(wing_entry.flags & UAV_FLAG_WING_LEFT_DESTROYED, 0);
    assert_ne!(wing_entry.flags & UAV_FLAG_ON_FIRE, 0);

    // Wait until burning spiral hits ground -> live warhead must detonate!
    let mut crash_detonated = false;
    for _ in 0..300 {
        let pkts = s.ticks_all(1);
        if decode_all_packets(&pkts).into_iter().any(|m| {
            matches!(
                m,
                ServerMessage::UavDespawn(d) if d.uav_id == uav2_id && d.warhead_detonated
            )
        }) {
            crash_detonated = true;
            break;
        }
    }
    assert!(
        crash_detonated,
        "Shahed in BurningSpiral must still detonate live warhead on ground impact"
    );

    // Shahed #3: 2x 12.7 mm hits to rear `engine_box` (from tail toward -Z) -> EngineKillSpiral.
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
            launcher_id,
            action: 2,
            target_yaw_rad: 0.0,
        }),
    );
    s.ticks_all(285);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLaunchOrder(UavLaunchOrderMsg {
            launcher_id,
            uav_spec_id: "shahed_136".into(),
            terminal_mode: 1,
            default_cruise_alt_m: 60.0,
            dive_angle_deg: 48.0,
            orbit_radius_m: 120.0,
            waypoints: Vec::new(),
            target_pos: [0.0, ground_y, -500.0],
        }),
    );
    let pkts = s.ticks_all(25);
    let uav3_id = decode_all_packets(&pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) => Some(u.uav_id),
            _ => None,
        })
        .unwrap();
    let (engine_target, uav3_vel) = {
        let world = s.dim_world();
        let reg = world.resource::<UavRegistry>();
        let cat = world.resource::<UavCatalog>();
        let uav = reg.find_uav(uav3_id).unwrap();
        let spec = cat.get_uav("shahed_136").unwrap();
        let zi = uav
            .hit_zones
            .iter()
            .position(|z| z.id == "engine_box")
            .unwrap();
        (
            uav.world_hitbox_obb(zi, spec.units_per_meter).unwrap().0,
            uav.vel(),
        )
    };
    let predicted_engine = engine_target + uav3_vel * 0.05;
    let tail_dir = GlamDVec3::NEG_Z;
    s.spawn_bullet(
        12.7,
        predicted_engine - tail_dir * 6.0,
        tail_dir,
        900.0,
        TEAM_ENEMY,
    );
    s.spawn_bullet(
        12.7,
        predicted_engine - tail_dir * 8.0,
        tail_dir,
        900.0,
        TEAM_ENEMY,
    );
    let eng_pkts = s.ticks_all(2);
    let eng_entry = decode_all_packets(&eng_pkts)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::UavStateBatch(b) => b.entries.into_iter().find(|e| e.uav_id == uav3_id),
            _ => None,
        })
        .next_back()
        .unwrap();
    assert_eq!(eng_entry.flight_phase, UavFlightPhase::BurningSpiral);
    assert_ne!(eng_entry.flags & UAV_FLAG_ENGINE_DAMAGED, 0);
    assert_eq!(eng_entry.prop_rpm, 0.0);
}

#[test]
fn puma_hand_launch_lrf_laser_spot_and_gimbal_recon_spot() {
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
    // Slot 0 is occupied by auto-granted tactical_radio on join.
    assert!(s.give_item(op_ent, ITEM_ID_RQ20_PUMA, Some(1)));
    assert!(s.give_item(op_ent, ITEM_ID_EW_JAMMER_DOME, Some(2)));
    s.select_slot(op_ent, 2);

    // Activate carried EW jammer in RadioNarrow mode (`jam_mode: 1`) so it doesn't apply 0.35x UavOnly
    // fratricide interference to our own Puma launched 2 m away, while still appearing as UNIT_KIND_EW_JAMMER=6!
    s.send_sector0(
        op_sess,
        &ClientMessage::EwJammerConfig(sector0_protocol::messages::EwJammerConfigMsg {
            jammer_id: 0,
            active: true,
            jam_mode: 1, // RadioNarrow
            center_freq_khz: 88_000,
            bandwidth_khz: 500,
        }),
    );
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 1,
            target_jammer_id: 0,
            vehicle_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.7, -0.7, 0.0],
        }),
    );
    s.ticks_all(2);

    // Also place, reload & fire Shahed launcher briefly to verify UNIT_KIND_LOITERING_UAV = 5 on snapshot.
    assert!(s.give_item(op_ent, ITEM_ID_SHAHED_LAUNCHER_RAIL, Some(3)));
    assert!(s.give_item(op_ent, ITEM_ID_SHAHED_136, None));
    s.select_slot(op_ent, 3);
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
    let lpkts = s.ticks_all(2);
    let rail_id = decode_all_packets(&lpkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavLauncherState(ls) => Some(ls.launcher_id),
            _ => None,
        })
        .unwrap();
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
            launcher_id: rail_id,
            action: 2,
            target_yaw_rad: 0.0,
        }),
    );
    s.ticks_all(125);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLaunchOrder(UavLaunchOrderMsg {
            launcher_id: rail_id,
            uav_spec_id: "shahed_136".into(),
            terminal_mode: 1,
            default_cruise_alt_m: 120.0,
            dive_angle_deg: 48.0,
            orbit_radius_m: 120.0,
            waypoints: Vec::new(),
            target_pos: [0.0, ground_y, -800.0],
        }),
    );
    s.ticks_all(2);

    // Spawn enemy tank at ~1030 m off-axis (+X=180) so it is well clear of proving-ground targets on X=0,
    // beyond infantry 900 m spot range, and inside Puma's 1100 m spot range.
    let enemy_tank_pos = GlamDVec3::new(180.0, ground_y, -1020.0);
    let enemy_tank = s.spawn_vehicle("t90m_proryv", enemy_tank_pos, 0.0, TEAM_ENEMY);

    // Hand-launch RQ-20 Puma.
    s.select_slot(op_ent, 1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 2,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.37, -0.93],
            drone_id: ITEM_ID_RQ20_PUMA.into(),
            battery_installed: false,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    let pkts = s.ticks_all(6);
    assert!(!s.has_item_anywhere(op_ent, ITEM_ID_RQ20_PUMA));
    let puma_spawn = decode_all_packets(&pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) => Some(u),
            _ => None,
        })
        .expect("HandLaunchPuma emits UavSpawn");
    assert_eq!(puma_spawn.spec_id, "rq20_puma");

    // Verify TacticalMapSnapshot shows friendly UNIT_KIND_RECON_UAV=4 & UNIT_KIND_EW_JAMMER=6, NOT enemy tank yet.
    let snap_before: TacticalMapSnapshotMsg = decode_packets_for(&pkts, op_sess)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::TacticalMapSnapshot(sn) => Some(sn),
            _ => None,
        })
        .next_back()
        .expect("4 Hz snapshot emitted");
    assert!(
        snap_before
            .blips
            .iter()
            .any(|b| b.team == TEAM_FRIENDLY && b.unit_kind == UNIT_KIND_RECON_UAV),
        "Puma must appear as UNIT_KIND_RECON_UAV=4"
    );
    assert!(
        snap_before
            .blips
            .iter()
            .any(|b| b.team == TEAM_FRIENDLY && b.unit_kind == UNIT_KIND_LOITERING_UAV),
        "Shahed must appear as UNIT_KIND_LOITERING_UAV=5"
    );
    assert!(
        snap_before
            .blips
            .iter()
            .any(|b| b.team == TEAM_FRIENDLY && b.unit_kind == UNIT_KIND_EW_JAMMER),
        "active EW jammer must appear as UNIT_KIND_EW_JAMMER=6"
    );
    assert!(
        !snap_before.blips.iter().any(|b| b.id == enemy_tank),
        "unspotted enemy tank must be hidden from TacticalMapSnapshot"
    );

    // Enter Puma camera feed and verify StrategicCameraView + non-conflict with StrategicViewCenter(false).
    s.send_sector0(
        op_sess,
        &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
            action: 0,
            uav_id: puma_spawn.uav_id,
        }),
    );
    s.ticks_all(2);
    {
        let world = s.dim_world();
        assert!(
            world
                .entity(op_ent)
                .get::<UavCameraStreamActive>()
                .is_some()
        );
        assert!(world.entity(op_ent).get::<StrategicCameraView>().is_some());
    }
    s.send_sector0(
        op_sess,
        &ClientMessage::StrategicViewCenter(StrategicViewCenterMsg {
            chunk_x: 0,
            chunk_z: 0,
            radius: 10,
            active: false,
        }),
    );
    s.ticks_all(1);
    {
        let world = s.dim_world();
        assert!(
            world.entity(op_ent).get::<StrategicCameraView>().is_some(),
            "closing ArtilleryMapScreen must not strip live UAV StrategicCameraView"
        );
    }

    // Compute exact yaw/pitch from Puma gimbal to enemy tank (at ~1030 m range).
    let (gimbal_pos, aim_yaw, aim_pitch) = {
        let world = s.dim_world();
        let reg = world.resource::<UavRegistry>();
        let puma = reg.find_uav(puma_spawn.uav_id).unwrap();
        let gp = puma.pos();
        let to_t = (enemy_tank_pos + GlamDVec3::Y * 1.2) - gp;
        let horiz = to_t.x.hypot(to_t.z).max(1e-6);
        let yaw = (-to_t.x).atan2(-to_t.z) as f32;
        let pitch = (to_t.y / horiz).atan() as f32;
        (gp, yaw, pitch)
    };

    // Ping LRF laser & spot target through Puma gimbal.
    s.send_sector0(
        op_sess,
        &ClientMessage::UavGimbalControl(UavGimbalControlMsg {
            uav_id: puma_spawn.uav_id,
            gimbal_yaw_rad: aim_yaw,
            gimbal_pitch_rad: aim_pitch,
            zoom_index: 2,
            sensor_mode: 2,
            action: 5, // LrfLaserPing
        }),
    );
    s.ticks_all(1);
    let to_t_dir = ((enemy_tank_pos + GlamDVec3::Y * 1.2) - gimbal_pos).normalize();
    s.send_sector0(
        op_sess,
        &ClientMessage::SpotTargetRequest(SpotTargetRequestMsg {
            eye_pos: gimbal_pos.to_array(),
            look_dir: to_t_dir.as_vec3().to_array(),
            flags: 1,
        }),
    );
    let spot_pkts = s.ticks_all(6);
    let msgs = decode_packets_for(&spot_pkts, op_sess);

    let spot_fb = msgs
        .iter()
        .find_map(|m| match m {
            ServerMessage::SpotFeedback(sf) => Some(*sf),
            _ => None,
        })
        .expect("SpotTargetRequest from Puma gimbal emits SpotFeedback");
    assert!(
        spot_fb.hit && spot_fb.target_id == Some(enemy_tank),
        "Puma gimbal must spot enemy tank up to 1100 m: {spot_fb:?}"
    );

    let snap_after = msgs
        .iter()
        .filter_map(|m| match m {
            ServerMessage::TacticalMapSnapshot(sn) => Some(sn.clone()),
            _ => None,
        })
        .next_back()
        .expect("4 Hz snapshot after spot");
    assert!(
        !snap_after.laser_spots.is_empty(),
        "LRF ping from Puma must populate LaserSpotBlip"
    );
    let enemy_blip = snap_after
        .blips
        .iter()
        .find(|b| b.id == enemy_tank)
        .expect("spotted enemy tank must appear on TacticalMapSnapshot");
    assert!(enemy_blip.remaining_s > 7.5 && enemy_blip.remaining_s <= 10.0);

    // Hit belly-mounted `gimbal` hitbox from underneath -> UAV_FLAG_GIMBAL_DESTROYED + forced camera detach.
    let (gimbal_obb_center, puma_vel) = {
        let world = s.dim_world();
        let reg = world.resource::<UavRegistry>();
        let cat = world.resource::<UavCatalog>();
        let uav = reg.find_uav(puma_spawn.uav_id).unwrap();
        let spec = cat.get_uav("rq20_puma").unwrap();
        let zi = uav.hit_zones.iter().position(|z| z.id == "gimbal").unwrap();
        (
            uav.world_hitbox_obb(zi, spec.units_per_meter).unwrap().0,
            uav.vel(),
        )
    };
    let predicted_gimbal = gimbal_obb_center + puma_vel * 0.05;
    s.spawn_bullet(
        12.7,
        predicted_gimbal - GlamDVec3::Y * 5.0,
        GlamDVec3::Y,
        850.0,
        TEAM_ENEMY,
    );
    let g_pkts = s.ticks_all(2);
    let g_msgs = decode_packets_for(&g_pkts, op_sess);
    assert!(
        g_msgs.iter().any(|m| matches!(
            m,
            ServerMessage::FpvLinkTelemetry(t) if t.uav_id == 0
        )),
        "gimbal destruction must immediately send FpvLinkTelemetry(uav_id=0)"
    );
    let batch_flags = g_msgs
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::UavStateBatch(b) => b
                .entries
                .into_iter()
                .find(|e| e.uav_id == puma_spawn.uav_id),
            _ => None,
        })
        .next_back()
        .expect("Puma stays airborne after gimbal destruction");
    assert_ne!(batch_flags.flags & UAV_FLAG_GIMBAL_DESTROYED, 0);
    assert_eq!(batch_flags.flags & UAV_FLAG_OPERATOR_LIVE, 0);
}

#[test]
fn lancet_catapult_zero_backblast_and_optical_lock_ew_vs_smoke() {
    let mut s = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_anchor, op_sess) = s.join_player_facing(
        OP_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 0.0),
        0.0,
        0.0,
    );
    let (_ally_anchor, ally_sess) = s.join_player_facing(
        ALLY_UUID,
        "EnemyAbramsCrew",
        DVec3::new(20.0, ground_y, -190.0),
        0.0,
        0.0,
    );
    let op_ent = s.player_entity(op_sess);
    assert!(s.give_item(op_ent, ITEM_ID_LANCET_3_CATAPULT, Some(1)));
    assert!(s.give_item(op_ent, ITEM_ID_LANCET_3, None));
    assert!(s.give_item(op_ent, ITEM_ID_LANCET_3, None));
    s.select_slot(op_ent, 1);

    // Place lancet_3_catapult and wait 3.0 s (60 ticks) deploy time, then load lancet_3 (4.0 s).
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 1,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, -0.65, -0.76],
            drone_id: ITEM_ID_LANCET_3_CATAPULT.into(),
            battery_installed: false,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    let pkts = s.ticks_all(62);
    let cat_id = decode_all_packets(&pkts)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::UavLauncherState(ls) if ls.spec_id == "lancet_3_catapult" => {
                Some(ls.launcher_id)
            }
            _ => None,
        })
        .next_back()
        .expect("Lancet catapult deploys cleanly");
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
            launcher_id: cat_id,
            action: 2,
            target_yaw_rad: 0.0,
        }),
    );
    s.ticks_all(85);

    // Spawn enemy M1A2 SEPv3 Abrams with an active mounted EW jammer dome!
    let abrams_pos = GlamDVec3::new(0.0, ground_y, -180.0);
    let abrams_id = s.spawn_vehicle("m1a2_sepv3_abrams", abrams_pos, 0.0, TEAM_ENEMY);
    let ally_ent = s.player_entity(ally_sess);
    assert!(s.give_item(ally_ent, ITEM_ID_EW_JAMMER_DOME, Some(1)));
    s.select_slot(ally_ent, 1);
    // Attach ACTIVE EW jammer to enemy Abrams from 3 m in front of its hull (-172.5 -> -180.0).
    {
        let world = s.dim_world();
        if let Some(mut tf) = world.get_mut::<Transform>(ally_ent) {
            tf.translation = DVec3::new(0.0, ground_y, -172.5);
        }
    }
    s.ticks_all(1);
    s.send_sector0(
        ally_sess,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 3, // ToggleCarried active before mounting onto vehicle!
            target_jammer_id: 0,
            vehicle_id: 0,
            eye_pos: [0.0, ground_y + 1.62, -172.5],
            look_dir: [0.0, -0.1, -0.995],
        }),
    );
    s.ticks_all(1);
    s.send_sector0(
        ally_sess,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 0,
            target_jammer_id: 0,
            vehicle_id: abrams_id,
            eye_pos: [0.0, ground_y + 1.62, -172.5],
            look_dir: [0.0, -0.15, -0.988],
        }),
    );
    let j_pkts = s.ticks_all(2);
    let abrams_state = decode_all_packets(&j_pkts)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::VehicleState(vs) if vs.vehicle_id == abrams_id => Some(vs),
            _ => None,
        })
        .next_back()
        .unwrap();
    assert_ne!(
        abrams_state.ext_flags & EXT_FLAG_EW_JAMMER_MOUNTED,
        0,
        "Abrams must have active mounted EW jammer dome"
    );

    // Launch Lancet #1 from catapult and verify ZERO BackblastEvent & ZERO BLAST_SOURCE_RATO_LAUNCH!
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLaunchOrder(UavLaunchOrderMsg {
            launcher_id: cat_id,
            uav_spec_id: "lancet_3".into(),
            terminal_mode: 1,
            default_cruise_alt_m: 85.0,
            dive_angle_deg: 55.0,
            orbit_radius_m: 95.0,
            waypoints: Vec::new(),
            target_pos: abrams_pos.to_array(),
        }),
    );
    let launch_pkts = s.ticks_all(15);
    let launch_msgs = decode_all_packets(&launch_pkts);
    assert!(
        launch_msgs
            .iter()
            .all(|m| !matches!(m, ServerMessage::BackblastEvent(_))),
        "Lancet catapult must produce ZERO BackblastEvent"
    );
    assert!(
        launch_msgs.iter().all(|m| !matches!(
            m,
            ServerMessage::BlastWaveEvent(bw) if bw.source_kind == BLAST_SOURCE_RATO_LAUNCH
        )),
        "Lancet catapult must produce ZERO RATO blast wave"
    );
    let lancet1_id = launch_msgs
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) => Some(u.uav_id),
            _ => None,
        })
        .expect("Lancet spawns");

    // First verify Review Fix #1: while Lancet's nose points north (-Z) and climbs (+22 deg),
    // spawning an off-nose enemy target 90 deg left (-40, y, pos.z) and sending spoofed gimbal angles
    // aimed at that side tank MUST be rejected because lancet_3 locks strictly to airframe nose boresight!
    let lancet_z_now = {
        let world = s.dim_world();
        world
            .resource::<UavRegistry>()
            .find_uav(lancet1_id)
            .unwrap()
            .pos()
            .z
    };
    let _off_axis_tank = s.spawn_vehicle(
        "t55am",
        GlamDVec3::new(-45.0, ground_y, lancet_z_now),
        0.0,
        TEAM_ENEMY,
    );
    s.send_sector0(
        op_sess,
        &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
            action: 0,
            uav_id: lancet1_id,
        }),
    );
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavGimbalControl(UavGimbalControlMsg {
            uav_id: lancet1_id,
            gimbal_yaw_rad: std::f32::consts::FRAC_PI_2,
            gimbal_pitch_rad: -0.25,
            zoom_index: 1,
            sensor_mode: 0,
            action: 3, // RequestOpticalLock spoofed 90 deg off-nose
        }),
    );
    s.ticks_all(2);
    {
        let world = s.dim_world();
        let uav = world
            .resource::<UavRegistry>()
            .find_uav(lancet1_id)
            .unwrap();
        assert_eq!(
            uav.optical_lock_vehicle_id, 0,
            "off-nose target (90 deg) must NEVER optically lock via spoofed gimbal angles"
        );
    }

    // Command DiveNow so Lancet noses onto Abrams until its nose boresight falls inside 2.5 deg (<= 400 m).
    s.send_sector0(
        op_sess,
        &ClientMessage::UavCommand(UavCommandMsg {
            uav_id: lancet1_id,
            action: 0,
            new_target_pos: Some((abrams_pos + GlamDVec3::Y * 1.1).to_array()),
        }),
    );
    let mut nose_aligned = false;
    for _ in 0..220 {
        s.ticks_all(1);
        if let Some((dist, deg)) = s.uav_nose_angle_deg(lancet1_id, abrams_pos + GlamDVec3::Y * 1.1)
            && (45.0..=400.0).contains(&dist)
            && deg <= 2.5
        {
            nose_aligned = true;
            break;
        }
    }
    assert!(
        nose_aligned,
        "Lancet dive must bring airframe nose within 2.5 deg cone on Abrams"
    );

    s.send_sector0(
        op_sess,
        &ClientMessage::UavGimbalControl(UavGimbalControlMsg {
            uav_id: lancet1_id,
            gimbal_yaw_rad: 0.0,
            gimbal_pitch_rad: 0.0,
            zoom_index: 1,
            sensor_mode: 0,
            action: 3, // RequestOpticalLock along nose boresight
        }),
    );
    let lock_pkts = s.ticks_all(2);
    let lock_tel = decode_packets_for(&lock_pkts, op_sess)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::FpvLinkTelemetry(t) => Some(t),
            _ => None,
        })
        .next_back()
        .expect("FpvLinkTelemetry emitted on lock");
    assert_eq!(lock_tel.optical_lock_vehicle_id, abrams_id);

    // Step Lancet #1 down through the active EW jammer dome:
    // Review Focus #3: link_q drops to 0.0, yet OpticalTerminalLock continues and KZ-6 hits Abrams!
    let mut saw_zero_link = false;
    let mut saw_optical_locked_during_zero_link = false;
    let mut hit_abrams = false;
    for _ in 0..160 {
        let pkts = s.ticks_all(1);
        let msgs = decode_all_packets(&pkts);
        let mut cur_zero = false;
        for m in &msgs {
            if let ServerMessage::FpvLinkTelemetry(t) = m
                && t.uav_id == lancet1_id
                && t.link_q == 0.0
            {
                saw_zero_link = true;
                cur_zero = true;
            }
        }
        if cur_zero {
            for m in &msgs {
                if let ServerMessage::UavStateBatch(b) = m
                    && let Some(e) = b.entries.iter().find(|e| e.uav_id == lancet1_id)
                    && e.flight_phase == UavFlightPhase::OpticalTerminalLock
                    && (e.flags & UAV_FLAG_OPTICAL_LOCK) != 0
                {
                    saw_optical_locked_during_zero_link = true;
                }
            }
        }
        for m in &msgs {
            if let ServerMessage::UavDespawn(d) = m
                && d.uav_id == lancet1_id
                && d.hit_vehicle_id == Some(abrams_id)
                && d.warhead_detonated
            {
                hit_abrams = true;
            }
        }
        if hit_abrams {
            break;
        }
    }
    assert!(
        saw_zero_link,
        "active EW jammer dome must drive link_q to 0.0 near Abrams"
    );
    assert!(
        saw_optical_locked_during_zero_link,
        "Lancet must preserve OpticalTerminalLock even while link_q == 0.0"
    );
    assert!(
        hit_abrams,
        "OpticalTerminalLock Lancet must impact Abrams through EW jammer"
    );
    let impact_check = s.vehicle_clone(abrams_id);
    assert!(
        impact_check.damage.knocked_out
            || impact_check.damage.era_depleted_mask(
                s.dim_world()
                    .resource::<VehicleCatalog>()
                    .get("m1a2_sepv3_abrams")
                    .unwrap()
            ) != 0
            || impact_check.damage.fuel_fire_active
            || impact_check.damage.modules.iter().any(|m| m.hp < m.max_hp),
        "KZ-6 HEAT strike must deal penetration/ERA/module damage to Abrams"
    );

    // Suite 3B (Smoke break test): Reload & launch Lancet #2, lock on fresh Abrams #2, then drop smoke between them!
    s.dim_world().resource_mut::<SmokeClouds>().0.clear();
    let abrams2_pos = GlamDVec3::new(0.0, ground_y, -210.0);
    let abrams2_id = s.spawn_vehicle("m1a2_sepv3_abrams", abrams2_pos, 0.0, TEAM_ENEMY);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
            launcher_id: cat_id,
            action: 2,
            target_yaw_rad: 0.0,
        }),
    );
    s.ticks_all(125); // 6.0 s catapult reload
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLaunchOrder(UavLaunchOrderMsg {
            launcher_id: cat_id,
            uav_spec_id: "lancet_3".into(),
            terminal_mode: 1,
            default_cruise_alt_m: 85.0,
            dive_angle_deg: 55.0,
            orbit_radius_m: 95.0,
            waypoints: Vec::new(),
            target_pos: abrams2_pos.to_array(),
        }),
    );
    let pkts = s.ticks_all(30);
    let lancet2_id = decode_all_packets(&pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) => Some(u.uav_id),
            _ => None,
        })
        .unwrap();

    s.send_sector0(
        op_sess,
        &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
            action: 0,
            uav_id: lancet2_id,
        }),
    );
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavCommand(UavCommandMsg {
            uav_id: lancet2_id,
            action: 0,
            new_target_pos: Some((abrams2_pos + GlamDVec3::Y * 1.1).to_array()),
        }),
    );
    let mut nose2_aligned = false;
    for _ in 0..220 {
        s.ticks_all(1);
        if let Some((dist, deg)) =
            s.uav_nose_angle_deg(lancet2_id, abrams2_pos + GlamDVec3::Y * 1.1)
            && (45.0..=380.0).contains(&dist)
            && deg <= 2.5
        {
            nose2_aligned = true;
            break;
        }
    }
    assert!(nose2_aligned, "Lancet #2 must align nose onto Abrams #2");
    let u2_pos = s
        .dim_world()
        .resource::<UavRegistry>()
        .find_uav(lancet2_id)
        .unwrap()
        .pos();
    s.send_sector0(
        op_sess,
        &ClientMessage::UavGimbalControl(UavGimbalControlMsg {
            uav_id: lancet2_id,
            gimbal_yaw_rad: 0.0,
            gimbal_pitch_rad: 0.0,
            zoom_index: 0,
            sensor_mode: 0,
            action: 3, // RequestOpticalLock on airframe nose boresight
        }),
    );
    let l2_pkts = s.ticks_all(2);
    assert!(
        decode_packets_for(&l2_pkts, op_sess)
            .iter()
            .any(|m| matches!(m, ServerMessage::FpvLinkTelemetry(t) if t.optical_lock_vehicle_id == abrams2_id)),
        "Lancet #2 must engage OpticalLock when nose points at Abrams #2"
    );

    // Place an ActiveSmokeCloud directly between Lancet2 and Abrams2!
    let mid_smoke = u2_pos.lerp(abrams2_pos + GlamDVec3::Y * 1.2, 0.55);
    {
        let world = s.dim_world();
        let mut clouds = world.resource_mut::<SmokeClouds>();
        clouds.0.push(SmokeCloudEntry {
            cloud_id: 7777,
            vehicle_id: abrams2_id,
            center: mid_smoke,
            velocity: Vec3::ZERO,
            radius_m: 16.0,
            remaining_s: 30.0,
            blocks_thermal: true,
        });
    }
    let smoke_pkts = s.ticks_all(2);
    let entry_after_smoke = decode_all_packets(&smoke_pkts)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::UavStateBatch(b) => {
                b.entries.into_iter().find(|e| e.uav_id == lancet2_id)
            }
            _ => None,
        })
        .next_back()
        .unwrap();
    assert_eq!(
        entry_after_smoke.flags & UAV_FLAG_OPTICAL_LOCK,
        0,
        "ActiveSmokeCloud between seeker and target must break OpticalLock immediately"
    );
    assert_ne!(
        entry_after_smoke.flight_phase,
        UavFlightPhase::OpticalTerminalLock
    );
}

#[test]
fn operator_forced_camera_detach_on_damage_concussion_downed_and_vehicle_entry() {
    let mut s = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (anchor, op_sess) = s.join_player_facing(
        OP_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 0.0),
        0.0,
        0.0,
    );
    let op_ent = s.player_entity(op_sess);
    assert!(s.give_item(op_ent, ITEM_ID_RQ20_PUMA, Some(1)));
    assert!(s.give_item(op_ent, ITEM_ID_LANCET_3_CATAPULT, Some(2)));
    assert!(s.give_item(op_ent, ITEM_ID_LANCET_3, None));

    // 1) Puma active camera -> PlayerMedicalDamageEvent -> detach & Puma keeps orbiting.
    s.select_slot(op_ent, 1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 2,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.37, -0.93],
            drone_id: ITEM_ID_RQ20_PUMA.into(),
            battery_installed: false,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    let pkts = s.ticks_all(2);
    let puma_id = decode_all_packets(&pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) => Some(u.uav_id),
            _ => None,
        })
        .unwrap();
    s.send_sector0(
        op_sess,
        &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
            action: 0,
            uav_id: puma_id,
        }),
    );
    s.ticks_all(1);
    {
        let world = s.dim_world();
        world.write_message(PlayerMedicalDamageEvent::simple(
            op_ent,
            BodyZone::LeftArm,
            12.0,
            DamageCause::Ballistic,
            [0.0; 3],
        ));
    }
    let dmg_pkts = s.ticks_all(2);
    let msgs = decode_packets_for(&dmg_pkts, op_sess);
    assert!(
        msgs.iter()
            .any(|m| matches!(m, ServerMessage::FpvLinkTelemetry(t) if t.uav_id == 0))
    );
    {
        let world = s.dim_world();
        assert!(world.entity(op_ent).get::<StrategicCameraView>().is_none());
        let reg = world.resource::<UavRegistry>();
        assert!(reg.operator_live_uav(op_ent).is_none());
        assert!(
            reg.find_uav(puma_id).is_some(),
            "Puma continues autonomous flight"
        );
    }

    // Heal & re-enter Puma, then test Downed transition forced detach.
    {
        let world = s.dim_world();
        if let Some(mut med) = world.get_mut::<PlayerMedical>(op_ent) {
            med.0 = PlayerMedicalState::new();
        }
    }
    s.send_sector0(
        op_sess,
        &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
            action: 0,
            uav_id: puma_id,
        }),
    );
    s.ticks_all(1);
    {
        let world = s.dim_world();
        world.get_mut::<PlayerMedical>(op_ent).unwrap().0.life_state =
            LifeState::Downed { bleedout_s: 30.0 };
    }
    let down_pkts = s.ticks_all(2);
    assert!(
        decode_packets_for(&down_pkts, op_sess)
            .iter()
            .any(|m| matches!(m, ServerMessage::FpvLinkTelemetry(t) if t.uav_id == 0))
    );

    // Restore alive for concussion & vehicle seat entry tests using Lancet-3.
    {
        let world = s.dim_world();
        let mut med = world.get_mut::<PlayerMedical>(op_ent).unwrap();
        med.0 = PlayerMedicalState::new();
    }
    s.select_slot(op_ent, 2);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 1,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, -0.65, -0.76],
            drone_id: ITEM_ID_LANCET_3_CATAPULT.into(),
            battery_installed: false,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    let pkts = s.ticks_all(62);
    let cat_id = decode_all_packets(&pkts)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::UavLauncherState(ls) if ls.spec_id == "lancet_3_catapult" => {
                Some(ls.launcher_id)
            }
            _ => None,
        })
        .next_back()
        .unwrap();
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
            launcher_id: cat_id,
            action: 2,
            target_yaw_rad: 0.0,
        }),
    );
    s.ticks_all(85);

    let enemy_t55 = s.spawn_vehicle(
        "t55am",
        GlamDVec3::new(0.0, ground_y, -240.0),
        0.0,
        TEAM_ENEMY,
    );
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLaunchOrder(UavLaunchOrderMsg {
            launcher_id: cat_id,
            uav_spec_id: "lancet_3".into(),
            terminal_mode: 1,
            default_cruise_alt_m: 85.0,
            dive_angle_deg: 55.0,
            orbit_radius_m: 95.0,
            waypoints: Vec::new(),
            target_pos: [0.0, ground_y, -240.0],
        }),
    );
    let pkts = s.ticks_all(25);
    let lancet_id = decode_all_packets(&pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) => Some(u.uav_id),
            _ => None,
        })
        .unwrap();

    // 2) Vehicle entry forced detach while operator is flying Lancet in manual camera (no optical lock).
    // Spawn tank ahead along operator's +Z view cone (yaw_deg=0 -> +Z in MCRS) so SeatAction(Enter) passes view-cone check.
    let friendly_tank = s.spawn_vehicle(
        "m1a2_sepv3_abrams",
        GlamDVec3::new(0.0, ground_y, 5.5),
        0.0,
        TEAM_FRIENDLY,
    );
    s.send_sector0(
        op_sess,
        &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
            action: 0,
            uav_id: lancet_id,
        }),
    );
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::FpvControlInput(FpvControlInputMsg {
            uav_id: lancet_id,
            seq: 1,
            flight_mode: 0,
            throttle: 0.7,
            pitch: 0.0,
            roll: 0.0,
            yaw: 0.0,
            cam_tilt_deg: 0.0,
            flags: 0,
        }),
    );
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: friendly_tank,
            seat_id: "driver_main".into(),
        }),
    );
    let enter_pkts = s.ticks_all(2);
    assert!(
        decode_packets_for(&enter_pkts, op_sess)
            .iter()
            .any(|m| matches!(m, ServerMessage::FpvLinkTelemetry(t) if t.uav_id == 0)),
        "entering vehicle seat must immediately detach operator from UAV camera"
    );
    // Exit vehicle back onto foot.
    s.send_sector0(
        op_sess,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Exit,
            vehicle_id: friendly_tank,
            seat_id: String::new(),
        }),
    );
    s.ticks_all(2);

    // 3) Re-enter Lancet camera, align nose onto enemy T-55 via DiveNow, engage OpticalLock,
    //    then hit operator with concussion >= 0.45!
    s.send_sector0(
        op_sess,
        &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
            action: 0,
            uav_id: lancet_id,
        }),
    );
    s.ticks_all(1);
    let t55_aim = GlamDVec3::new(0.0, ground_y + 1.1, -240.0);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavCommand(UavCommandMsg {
            uav_id: lancet_id,
            action: 0,
            new_target_pos: Some(t55_aim.to_array()),
        }),
    );
    let mut t55_nose_ok = false;
    for _ in 0..220 {
        s.ticks_all(1);
        if let Some((dist, deg)) = s.uav_nose_angle_deg(lancet_id, t55_aim)
            && (45.0..=380.0).contains(&dist)
            && deg <= 2.5
        {
            t55_nose_ok = true;
            break;
        }
    }
    assert!(
        t55_nose_ok,
        "Lancet must point nose within 2.5 deg of T-55 before OpticalLock"
    );
    s.send_sector0(
        op_sess,
        &ClientMessage::UavGimbalControl(UavGimbalControlMsg {
            uav_id: lancet_id,
            gimbal_yaw_rad: 0.0,
            gimbal_pitch_rad: 0.0,
            zoom_index: 0,
            sensor_mode: 0,
            action: 3, // RequestOpticalLock on nose boresight
        }),
    );
    s.ticks_all(2);

    // BlastWave / ExplosionRequest ~30 m away with exclude_player = Some(op_ent) so HP damage is 0
    // and ONLY concussion (>= 0.45) triggers forced camera detach!
    let op_pos = s.dim_world().get::<Transform>(op_ent).unwrap().translation;
    {
        let world = s.dim_world();
        world.write_message(ExplosionRequest {
            center: GlamDVec3::new(op_pos.x, ground_y + 1.0, op_pos.z + 25.0),
            in_dir: Vec3::NEG_Y,
            seed: 99,
            blast_power: 14.5,
            blast_radius_m: 13.0,
            max_crater_depth: 0,
            exclude_player: Some(op_ent),
            tnt_eq_kg_override: Some(45.0),
            blast_source_kind: BLAST_SOURCE_SHAHED_DETONATION,
            ..Default::default()
        });
    }
    let conc_pkts = s.ticks_all(2);
    let conc_msgs = decode_packets_for(&conc_pkts, op_sess);
    assert!(
        conc_msgs
            .iter()
            .any(|m| matches!(m, ServerMessage::FpvLinkTelemetry(t) if t.uav_id == 0)),
        "concussion >= 0.45 must force camera detach even without direct HP damage"
    );
    {
        let world = s.dim_world();
        let uav = world.resource::<UavRegistry>().find_uav(lancet_id).unwrap();
        assert_eq!(
            uav.phase(),
            UavFlightPhase::OpticalTerminalLock,
            "Lancet with OpticalLock must continue diving after forced operator detach"
        );
        assert_eq!(uav.optical_lock_vehicle_id, enemy_t55);
    }

    // 4) Disconnect while live on Puma -> UAV_FLAG_OPERATOR_LIVE must clear cleanly.
    s.send_sector0(
        op_sess,
        &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
            action: 0,
            uav_id: puma_id,
        }),
    );
    s.ticks_all(2);
    s.disconnect_player(anchor, op_sess);
    {
        let world = s.dim_world();
        let reg = world.resource::<UavRegistry>();
        let puma = reg.find_uav(puma_id).unwrap();
        assert!(puma.operator_live.is_none());
        assert_eq!(puma.compute_flags(false, false) & UAV_FLAG_OPERATOR_LIVE, 0);
    }
}

#[test]
fn launcher_pack_up_inventory_safety_rotate_clears_pending_and_concurrent_cap() {
    let mut s = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_op_anchor, op_sess) = s.join_player_facing(
        OP_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 0.0),
        0.0,
        0.0,
    );
    let (_ally_anchor, ally_sess) = s.join_player_facing(
        ALLY_UUID,
        "PackerFull",
        DVec3::new(0.0, ground_y, 0.5),
        0.0,
        0.0,
    );
    let op_ent = s.player_entity(op_sess);
    let ally_ent = s.player_entity(ally_sess);

    // Give operator a Shahed launcher rail and place it at (0, ground_y, -1.9).
    assert!(s.give_item(op_ent, ITEM_ID_SHAHED_LAUNCHER_RAIL, Some(1)));
    s.select_slot(op_ent, 1);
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
    let pkts = s.ticks_all(2);
    let rail_id = decode_all_packets(&pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavLauncherState(ls) if ls.spec_id == "shahed_launcher_rail" => {
                Some(ls.launcher_id)
            }
            _ => None,
        })
        .unwrap();

    // 1) Finding #2A: PackUp with full inventory MUST fail cleanly without despawning launcher or losing item.
    s.fill_all_main_slots_with_radio(ally_ent);
    s.send_sector0(
        ally_sess,
        &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
            launcher_id: rail_id,
            action: 3, // PackUp
            target_yaw_rad: 0.0,
        }),
    );
    let full_pkts = s.ticks_all(2);
    assert!(
        decode_all_packets(&full_pkts)
            .iter()
            .all(|m| !matches!(m, ServerMessage::UavLauncherState(ls) if ls.launcher_id == rail_id && ls.state == 4)),
        "full inventory must reject PackUp and NEVER emit LAUNCHER_STATE_DESPAWNED"
    );
    assert!(
        s.dim_world()
            .resource::<UavRegistry>()
            .find_launcher(rail_id)
            .is_some(),
        "launcher must stay deployed when PackUp fails due to full inventory"
    );

    // 2) Armed PackUp returns rail + shahed_136 atomically; empty PackUp after firing returns rail only (no free drone).
    assert!(s.give_item(op_ent, ITEM_ID_SHAHED_136, None));
    assert!(s.give_item(op_ent, ITEM_ID_SHAHED_136, None));
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
            launcher_id: rail_id,
            action: 2, // ReloadDrone
            target_yaw_rad: 0.0,
        }),
    );
    s.ticks_all(125);
    // PackUp armed rail -> returns rail + shahed_136 cleanly.
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
            launcher_id: rail_id,
            action: 3, // PackUp armed launcher
            target_yaw_rad: 0.0,
        }),
    );
    s.ticks_all(2);
    assert!(
        s.dim_world()
            .resource::<UavRegistry>()
            .find_launcher(rail_id)
            .is_none(),
        "armed PackUp with space must return rail + drone"
    );
    assert!(s.has_item_anywhere(op_ent, ITEM_ID_SHAHED_LAUNCHER_RAIL));
    assert!(s.has_item_anywhere(op_ent, ITEM_ID_SHAHED_136));

    // Place rail again, reload, fire Shahed #1 -> rail becomes empty.
    s.select_slot(op_ent, 1);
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
    let rail_pkts2 = s.ticks_all(2);
    let mut rail_id = decode_all_packets(&rail_pkts2)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavLauncherState(ls) if ls.spec_id == "shahed_launcher_rail" => {
                Some(ls.launcher_id)
            }
            _ => None,
        })
        .unwrap();
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
            launcher_id: rail_id,
            action: 2,
            target_yaw_rad: 0.0,
        }),
    );
    s.ticks_all(125);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLaunchOrder(UavLaunchOrderMsg {
            launcher_id: rail_id,
            uav_spec_id: "shahed_136".into(),
            terminal_mode: 1,
            default_cruise_alt_m: 100.0,
            dive_angle_deg: 48.0,
            orbit_radius_m: 120.0,
            waypoints: Vec::new(),
            target_pos: [0.0, ground_y, -600.0],
        }),
    );
    s.ticks_all(10); // firing complete; loaded_drone=false, reserve_drones=0
    // PackUp empty launcher -> succeeds & returns rail without creating any free drone; re-place for Step 5.
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
            launcher_id: rail_id,
            action: 3,
            target_yaw_rad: 0.0,
        }),
    );
    s.ticks_all(2);
    assert!(
        s.dim_world()
            .resource::<UavRegistry>()
            .find_launcher(rail_id)
            .is_none(),
        "empty launcher must pack up cleanly"
    );
    assert!(s.has_item_anywhere(op_ent, ITEM_ID_SHAHED_LAUNCHER_RAIL));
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
    rail_id = decode_all_packets(&s.ticks_all(2))
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavLauncherState(ls) if ls.spec_id == "shahed_launcher_rail" => {
                Some(ls.launcher_id)
            }
            _ => None,
        })
        .unwrap();

    // 3) Finding #2C: PackUp on lancet_3_catapult rejected during 3.0s deploy, succeeds once idle & full.
    assert!(s.give_item(op_ent, ITEM_ID_LANCET_3_CATAPULT, Some(2)));
    s.select_slot(op_ent, 2);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 1,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, -0.65, -0.76],
            drone_id: ITEM_ID_LANCET_3_CATAPULT.into(),
            battery_installed: false,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    let cpkts = s.ticks_all(2);
    let cat1_id = decode_all_packets(&cpkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavLauncherState(ls) if ls.spec_id == "lancet_3_catapult" => {
                Some(ls.launcher_id)
            }
            _ => None,
        })
        .unwrap();
    // Try PackUp mid-deploy -> refused!
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
            launcher_id: cat1_id,
            action: 3,
            target_yaw_rad: 0.0,
        }),
    );
    s.ticks_all(2);
    assert!(
        s.dim_world()
            .resource::<UavRegistry>()
            .find_launcher(cat1_id)
            .is_some(),
        "PackUp must be refused while launcher is still deploying"
    );
    // Finish deploy -> PackUp succeeds & returns lancet_3_catapult item.
    s.ticks_all(62);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
            launcher_id: cat1_id,
            action: 3,
            target_yaw_rad: 0.0,
        }),
    );
    let pack_ok_pkts = s.ticks_all(2);
    assert!(
        decode_all_packets(&pack_ok_pkts).iter().any(|m| matches!(
            m,
            ServerMessage::UavLauncherState(ls) if ls.launcher_id == cat1_id && ls.state == 4
        )),
        "clean full-ammo idle PackUp must emit LAUNCHER_STATE_DESPAWNED"
    );
    assert!(s.has_item_anywhere(op_ent, ITEM_ID_LANCET_3_CATAPULT));

    // 4) Finding #5A: Manual RotateYaw clears stale pending_launch on auto-turn catapult.
    assert!(s.give_item(op_ent, ITEM_ID_LANCET_3, None));
    assert!(s.give_item(op_ent, ITEM_ID_LANCET_3, None));
    s.select_slot(op_ent, 2);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 1,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, -0.65, -0.76],
            drone_id: ITEM_ID_LANCET_3_CATAPULT.into(),
            battery_installed: false,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    let c2_pkts = s.ticks_all(62);
    let cat_a = decode_all_packets(&c2_pkts)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::UavLauncherState(ls) if ls.spec_id == "lancet_3_catapult" => {
                Some(ls.launcher_id)
            }
            _ => None,
        })
        .next_back()
        .unwrap();
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
            launcher_id: cat_a,
            action: 2,
            target_yaw_rad: 0.0,
        }),
    );
    s.ticks_all(85);
    // Issue off-azimuth launch (+X = 500 -> ~90 deg turn required), then immediately override with RotateYaw!
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLaunchOrder(UavLaunchOrderMsg {
            launcher_id: cat_a,
            uav_spec_id: "lancet_3".into(),
            terminal_mode: 1,
            default_cruise_alt_m: 95.0,
            dive_angle_deg: 55.0,
            orbit_radius_m: 95.0,
            waypoints: Vec::new(),
            target_pos: [500.0, ground_y, 0.0],
        }),
    );
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
            launcher_id: cat_a,
            action: 1, // RotateYaw manually
            target_yaw_rad: 0.4,
        }),
    );
    s.ticks_all(45);
    {
        let world = s.dim_world();
        let reg = world.resource::<UavRegistry>();
        let ca = reg.find_launcher(cat_a).unwrap();
        assert!(
            ca.loaded_drone && ca.pending_launch.is_none(),
            "manual RotateYaw must cancel pending_launch so launcher does not auto-fire later"
        );
    }

    // 5) Finding #5B: Two concurrent off-azimuth auto-turn launchers when 3 UAVs are active
    //    must enforce MAX_UAVS_PER_TEAM = 4 without breaching cap or wasting ammo on the 5th.
    assert!(s.give_item(op_ent, ITEM_ID_RQ20_PUMA, Some(3)));
    assert!(s.give_item(op_ent, ITEM_ID_LANCET_3_CATAPULT, Some(4)));
    // Bring team UAVs to 3 active (1 Shahed in flight + 2 launched -> launch 1 Puma + 1 Shahed/Catapult).
    s.select_slot(op_ent, 3);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 2,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.37, -0.93],
            drone_id: ITEM_ID_RQ20_PUMA.into(),
            battery_installed: false,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    s.ticks_all(2);
    // Reload & fire rail_id's 2nd Shahed -> now 3 friendly UAVs active (2 Shaheds + 1 Puma).
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
            launcher_id: rail_id,
            action: 2,
            target_yaw_rad: 0.0,
        }),
    );
    s.ticks_all(125);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLaunchOrder(UavLaunchOrderMsg {
            launcher_id: rail_id,
            uav_spec_id: "shahed_136".into(),
            terminal_mode: 1,
            default_cruise_alt_m: 110.0,
            dive_angle_deg: 48.0,
            orbit_radius_m: 120.0,
            waypoints: Vec::new(),
            target_pos: [0.0, ground_y, -700.0],
        }),
    );
    s.ticks_all(2);
    assert_eq!(
        s.dim_world()
            .resource::<UavRegistry>()
            .team_uav_count(TEAM_FRIENDLY),
        3
    );

    // Deploy second catapult `cat_b` cleanly facing north (0.0 yaw).
    s.select_slot(op_ent, 4);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 1,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, -0.65, -0.76],
            drone_id: ITEM_ID_LANCET_3_CATAPULT.into(),
            battery_installed: false,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    let cb_pkts = s.ticks_all(62);
    let cat_b = decode_all_packets(&cb_pkts)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::UavLauncherState(ls) if ls.spec_id == "lancet_3_catapult" => {
                Some(ls.launcher_id)
            }
            _ => None,
        })
        .next_back()
        .unwrap();
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
            launcher_id: cat_b,
            action: 2,
            target_yaw_rad: 0.0,
        }),
    );
    s.ticks_all(85);
    // Reset both cat_a and cat_b yaw to 0.0 before simultaneous off-azimuth launch orders.
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
            launcher_id: cat_a,
            action: 1,
            target_yaw_rad: 0.0,
        }),
    );
    s.ticks_all(25);
    assert_eq!(
        s.dim_world()
            .resource::<UavRegistry>()
            .team_uav_count(TEAM_FRIENDLY),
        3
    );

    for lid in [cat_a, cat_b] {
        s.send_sector0(
            op_sess,
            &ClientMessage::UavLaunchOrder(UavLaunchOrderMsg {
                launcher_id: lid,
                uav_spec_id: "lancet_3".into(),
                terminal_mode: 1,
                default_cruise_alt_m: 95.0,
                dive_angle_deg: 55.0,
                orbit_radius_m: 95.0,
                waypoints: Vec::new(),
                target_pos: [600.0, ground_y, 0.0],
            }),
        );
    }
    s.ticks_all(40);
    {
        let world = s.dim_world();
        let reg = world.resource::<UavRegistry>();
        assert_eq!(
            reg.team_uav_count(TEAM_FRIENDLY),
            sector0_server::uav_plugin::MAX_UAVS_PER_TEAM,
            "concurrent auto-turn launchers must NEVER exceed MAX_UAVS_PER_TEAM=4"
        );
        let la = reg.find_launcher(cat_a).unwrap();
        let lb = reg.find_launcher(cat_b).unwrap();
        assert_ne!(
            la.loaded_drone, lb.loaded_drone,
            "exactly one catapult fires while the blocked one preserves loaded_drone"
        );
        assert!(la.pending_launch.is_none() && lb.pending_launch.is_none());
    }
}

#[test]
fn camera_switch_occupancy_isolation_puma_zero_aim_closest_lrf_and_lancet_manual_dive() {
    let mut s = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_op_anchor, op_sess) = s.join_player_facing(
        OP_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 0.0),
        0.0,
        0.0,
    );
    let (_ally_anchor, ally_sess) = s.join_player_facing(
        ALLY_UUID,
        "Wingman",
        DVec3::new(1.5, ground_y, 0.0),
        0.0,
        0.0,
    );
    let op_ent = s.player_entity(op_sess);
    let ally_ent = s.player_entity(ally_sess);

    assert!(s.give_item(op_ent, ITEM_ID_RQ20_PUMA, Some(1)));
    assert!(s.give_item(op_ent, ITEM_ID_LANCET_3_CATAPULT, Some(2)));
    assert!(s.give_item(op_ent, ITEM_ID_LANCET_3, None));

    // Hand-launch Puma and deploy Lancet catapult.
    s.select_slot(op_ent, 1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 2,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, 0.37, -0.93],
            drone_id: ITEM_ID_RQ20_PUMA.into(),
            battery_installed: false,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    let pkts = s.ticks_all(4);
    let puma_id = decode_all_packets(&pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) if u.spec_id == "rq20_puma" => Some(u.uav_id),
            _ => None,
        })
        .unwrap();

    s.select_slot(op_ent, 2);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 1,
            target_uav_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 0.0],
            look_dir: [0.0, -0.65, -0.76],
            drone_id: ITEM_ID_LANCET_3_CATAPULT.into(),
            battery_installed: false,
            payload_id: String::new(),
            fiber_spool: false,
        }),
    );
    let c_pkts = s.ticks_all(62);
    let cat_id = decode_all_packets(&c_pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavLauncherState(ls) if ls.spec_id == "lancet_3_catapult" => {
                Some(ls.launcher_id)
            }
            _ => None,
        })
        .unwrap();
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
            launcher_id: cat_id,
            action: 2,
            target_yaw_rad: 0.0,
        }),
    );
    s.ticks_all(85);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavLaunchOrder(UavLaunchOrderMsg {
            launcher_id: cat_id,
            uav_spec_id: "lancet_3".into(),
            terminal_mode: 1,
            default_cruise_alt_m: 160.0,
            dive_angle_deg: 55.0,
            orbit_radius_m: 95.0,
            waypoints: Vec::new(),
            target_pos: [0.0, ground_y, -350.0],
        }),
    );
    let l_pkts = s.ticks_all(6);
    let lancet_id = decode_all_packets(&l_pkts)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::UavSpawn(u) if u.spec_id == "lancet_3" => Some(u.uav_id),
            _ => None,
        })
        .unwrap();

    // 1) Finding #3: OP watches Puma, Wingman watches Lancet.
    //    OP attempting UavCameraSwitch(Enter, lancet_id) MUST leave OP's Puma feed, StrategicCameraView,
    //    and UAV_FLAG_OPERATOR_LIVE cleanly intact without stranding or sending FpvLinkTelemetry(0)!
    s.send_sector0(
        op_sess,
        &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
            action: 0,
            uav_id: puma_id,
        }),
    );
    s.send_sector0(
        ally_sess,
        &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
            action: 0,
            uav_id: lancet_id,
        }),
    );
    s.ticks_all(2);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
            action: 0, // Enter occupied Lancet
            uav_id: lancet_id,
        }),
    );
    let occ_pkts = s.ticks_all(1);
    assert!(
        decode_packets_for(&occ_pkts, op_sess)
            .iter()
            .all(|m| !matches!(m, ServerMessage::FpvLinkTelemetry(t) if t.uav_id == 0)),
        "rejected switch to another player's UAV must NOT emit detach FpvLinkTelemetry(0)"
    );
    {
        let world = s.dim_world();
        assert!(world.entity(op_ent).get::<StrategicCameraView>().is_some());
        assert!(
            world
                .entity(op_ent)
                .get::<UavCameraStreamActive>()
                .is_some()
        );
        let reg = world.resource::<UavRegistry>();
        assert_eq!(
            reg.operator_live_uav(op_ent).map(|u| u.uav_id),
            Some(puma_id)
        );
        assert_eq!(
            reg.operator_live_uav(ally_ent).map(|u| u.uav_id),
            Some(lancet_id)
        );
    }

    // 2) Finding #1B: Exact (0.0, 0.0) gimbal aim on Puma works on GIMBAL_ACTION_UPDATE.
    s.send_sector0(
        op_sess,
        &ClientMessage::UavGimbalControl(UavGimbalControlMsg {
            uav_id: puma_id,
            gimbal_yaw_rad: 0.75,
            gimbal_pitch_rad: -0.35,
            zoom_index: 1,
            sensor_mode: 0,
            action: 0, // Update
        }),
    );
    s.ticks_all(1);
    s.send_sector0(
        op_sess,
        &ClientMessage::UavGimbalControl(UavGimbalControlMsg {
            uav_id: puma_id,
            gimbal_yaw_rad: 0.0,
            gimbal_pitch_rad: 0.0,
            zoom_index: 1,
            sensor_mode: 0,
            action: 0, // Exact (0.0, 0.0) must NOT be ignored!
        }),
    );
    let zero_aim_pkts = s.ticks_all(1);
    let puma_entry = decode_all_packets(&zero_aim_pkts)
        .into_iter()
        .filter_map(|m| match m {
            ServerMessage::UavStateBatch(b) => b.entries.into_iter().find(|e| e.uav_id == puma_id),
            _ => None,
        })
        .next_back()
        .unwrap();
    assert!(
        puma_entry.gimbal_yaw_rad.abs() < 1e-4 && puma_entry.gimbal_pitch_rad.abs() < 1e-4,
        "exact (0.0, 0.0) gimbal aim must apply cleanly to rq20_puma: yaw={}, pitch={}",
        puma_entry.gimbal_yaw_rad,
        puma_entry.gimbal_pitch_rad
    );

    // 3) Finding #4: raycast_gimbal_world_hit chooses the CLOSEST vehicle along ray even when
    //    far vehicle was spawned AFTER near vehicle, and blocks at SmokeCloudEntry!
    let puma_gp = {
        let world = s.dim_world();
        let reg = world.resource::<UavRegistry>();
        let cat = world.resource::<UavCatalog>();
        let puma = reg.find_uav(puma_id).unwrap();
        puma.gimbal_world_pos(cat.get_uav("rq20_puma").unwrap())
    };
    // Place near tank at (+26, -60, -85) and far tank collinear behind it along horizontal ray at (-165).
    let near_pos = GlamDVec3::new(26.0, ground_y, -85.0);
    let dir_ray = ((near_pos + GlamDVec3::Y * 1.1) - puma_gp).normalize();
    let far_point = puma_gp + dir_ray * ((near_pos + GlamDVec3::Y * 1.1).distance(puma_gp) + 65.0);
    let far_pos = GlamDVec3::new(far_point.x, ground_y, far_point.z);
    let _near_tank = s.spawn_vehicle("m1a2_sepv3_abrams", near_pos, 0.0, TEAM_ENEMY);
    let _far_tank = s.spawn_vehicle("t55am", far_pos, 0.0, TEAM_ENEMY);
    s.ticks_all(1);
    let (lrf_yaw, lrf_pitch) = {
        let gp = {
            let world = s.dim_world();
            let reg = world.resource::<UavRegistry>();
            let cat = world.resource::<UavCatalog>();
            reg.find_uav(puma_id)
                .unwrap()
                .gimbal_world_pos(cat.get_uav("rq20_puma").unwrap())
        };
        let to_n = (near_pos + GlamDVec3::Y * 1.1) - gp;
        let h = to_n.x.hypot(to_n.z).max(1e-6);
        ((-to_n.x).atan2(-to_n.z) as f32, (to_n.y / h).atan() as f32)
    };
    s.send_sector0(
        op_sess,
        &ClientMessage::UavGimbalControl(UavGimbalControlMsg {
            uav_id: puma_id,
            gimbal_yaw_rad: lrf_yaw,
            gimbal_pitch_rad: lrf_pitch,
            zoom_index: 1,
            sensor_mode: 0,
            action: 5, // LrfLaserPing
        }),
    );
    s.ticks_all(1);
    {
        let world = s.dim_world();
        let intel = world.resource::<TacticalIntelState>();
        let laser_pos = intel
            .laser_spots()
            .iter()
            .rfind(|l| l.spotter_id == uav_laser_spotter_id(puma_id))
            .expect("LRF hit near vehicle")
            .pos;
        let d_near = laser_pos.distance(near_pos + GlamDVec3::Y * 1.1);
        let d_far = laser_pos.distance(far_pos + GlamDVec3::Y * 1.1);
        assert!(
            d_near < 6.0 && d_near + 30.0 < d_far,
            "LRF raycast must pick closest vehicle (d_near={d_near:.2}, d_far={d_far:.2})"
        );
    }

    // Drop smoke directly between Puma and near_tank -> LRF hits smoke front surface!
    let gp_now = {
        let world = s.dim_world();
        let reg = world.resource::<UavRegistry>();
        let cat = world.resource::<UavCatalog>();
        reg.find_uav(puma_id)
            .unwrap()
            .gimbal_world_pos(cat.get_uav("rq20_puma").unwrap())
    };
    let smoke_center = gp_now.lerp(near_pos + GlamDVec3::Y * 1.1, 0.45);
    {
        let world = s.dim_world();
        let _ = world.resource_mut::<TacticalIntelState>().tick(10.0);
        world.resource_mut::<SmokeClouds>().0.push(SmokeCloudEntry {
            cloud_id: 9191,
            vehicle_id: 0,
            center: smoke_center,
            velocity: Vec3::ZERO,
            radius_m: 12.0,
            remaining_s: 20.0,
            blocks_thermal: true,
        });
    }
    s.send_sector0(
        op_sess,
        &ClientMessage::UavGimbalControl(UavGimbalControlMsg {
            uav_id: puma_id,
            gimbal_yaw_rad: lrf_yaw,
            gimbal_pitch_rad: lrf_pitch,
            zoom_index: 1,
            sensor_mode: 0,
            action: 5, // LrfLaserPing blocked by smoke
        }),
    );
    s.ticks_all(1);
    {
        let world = s.dim_world();
        let intel = world.resource::<TacticalIntelState>();
        let hit_pos = intel
            .laser_spots()
            .iter()
            .rfind(|l| l.spotter_id == uav_laser_spotter_id(puma_id))
            .expect("LRF strikes smoke cloud surface")
            .pos;
        assert!(
            hit_pos.distance(smoke_center) <= 13.0,
            "LRF must terminate at smoke cloud instead of punching through to vehicle behind it"
        );
    }

    // 4) Finding #6: Climb Lancet up to ~160 m cruise altitude first, then Ally drives
    //    ManualFpvFlight steep dive (~-51 deg over 160 m AGL until ground impact) and accelerates
    //    well beyond the old ~53.5 m/s cap (>= 68 m/s), with dive prop_rpm > 4500 & deflected elevons!
    s.ticks_all(500);
    let mut peak_speed = 0.0_f64;
    let mut saw_dive_rpm = false;
    let mut saw_elevon_deflection = false;
    for seq in 2_u32..88 {
        let pitch_cmd = if seq <= 18 { -1.0 } else { 0.0 };
        s.send_sector0(
            ally_sess,
            &ClientMessage::FpvControlInput(FpvControlInputMsg {
                uav_id: lancet_id,
                seq,
                flight_mode: 0,
                throttle: 1.0,
                pitch: pitch_cmd,
                roll: 0.25,
                yaw: 0.0,
                cam_tilt_deg: 0.0,
                flags: 0,
            }),
        );
        let mpkts = s.ticks_all(1);
        for m in decode_all_packets(&mpkts) {
            if let ServerMessage::UavStateBatch(b) = m
                && let Some(e) = b.entries.iter().find(|e| e.uav_id == lancet_id)
            {
                let spd = GlamDVec3::from_array(e.vel.map(f64::from)).length();
                peak_speed = peak_speed.max(spd);
                if e.prop_rpm > 4500.0 {
                    saw_dive_rpm = true;
                }
                if e.elevon_left_rad.abs() > 0.05 && e.elevon_right_rad.abs() > 0.05 {
                    saw_elevon_deflection = true;
                }
            }
        }
        let still_airborne = s
            .dim_world()
            .resource::<UavRegistry>()
            .find_uav(lancet_id)
            .is_some();
        if !still_airborne {
            break;
        }
    }
    assert!(
        peak_speed >= 68.0,
        "manual Lancet-3 steep dive from 160 m AGL must exceed old 53.5 m/s drag cap (>= 68 m/s), got {peak_speed:.2}"
    );
    assert!(
        saw_dive_rpm,
        "manual dive must ramp propeller RPM toward propeller_rpm_dive (5200)"
    );
    assert!(
        saw_elevon_deflection,
        "manual FpvControlInput must deflect elevons"
    );
}
