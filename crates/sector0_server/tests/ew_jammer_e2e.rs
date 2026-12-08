#![recursion_limit = "256"]

use std::f32::consts::FRAC_PI_2;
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
use mcrs_minecraft_engine_item::{ItemPlugin, Selected, Slots, Stacks};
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
use mcrs_minecraft_item_component::{CustomData, ItemModel, ItemName, MaxStackSize};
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
use mcrs_minecraft_text::Text;
use mcrs_minecraft_vanilla_inventory::{
    PlayerInventoryCommandsExt, VanillaInventoryPlugin, VanillaInventoryRequests,
};
use mcrs_voxel::{BlockStateId, LocalPos, SectionPos};
use sector0_data::ammo::{ShellDef, ShellKind};
use sector0_data::armor::ModuleKind;
use sector0_protocol::messages::{
    ClientMessage, EXT_FLAG_EW_JAMMER_MOUNTED, EwJammerConfigMsg, EwJammerMountActionMsg,
    SeatActionKind, SeatActionMsg, ServerMessage, VehicleStateMsg,
};
use sector0_protocol::{decode_server, encode_client};
use sector0_radio::STATION_88_KHZ;
use sector0_server::Sector0ServerPlugin;
use sector0_server::ballistics_plugin::PendingProjectileSpawn;
use sector0_server::destruct_plugin::ExplosionRequest;
use sector0_server::equipment_items::{
    EquipmentRequestSource, ITEM_ID_EW_JAMMER_DOME, ITEM_ID_TACTICAL_RADIO, SECTOR0_ITEM_TAG_KEY,
    SpawnedEquipmentGranted, build_equipment_stack, give_equipment_item, player_has_equipment,
    player_held_equipment, stack_equipment_id_from_custom_data,
};
use sector0_server::ew_jammer_plugin::EwJammerRegistry;
use sector0_server::intel_plugin::{TEAM_ENEMY, TEAM_FRIENDLY};
use sector0_server::proving_ground::GROUND_SURFACE_Y;
use sector0_server::vehicle_plugin::{
    NextIds, Vehicle, VehicleCatalog, VehicleIndex, VehicleOccupant, spawn_vehicle_with_team,
};

const OPERATOR_UUID: Uuid = Uuid::from_u128(0x000E_0001_0001);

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

    fn set_slot_raw(&mut self, player: Entity, slot: u16, item_id: Option<&'static str>) {
        let world = self.dim_world();
        world
            .run_system_once(
                move |mut commands: bevy_ecs::prelude::Commands,
                      players: bevy_ecs::prelude::Query<Option<&PlayerGameMode>>,
                      table: Option<bevy_ecs::prelude::Res<ItemTable>>,
                      vanilla_requests: Option<bevy_ecs::prelude::Res<VanillaInventoryRequests>>,
                      fallback_source: Option<bevy_ecs::prelude::Res<EquipmentRequestSource>>| {
                    let game_mode = players.get(player).ok().flatten();
                    match item_id {
                        Some(id) => {
                            let ok = sector0_server::equipment_items::place_equipment_in_slot(
                                player,
                                id,
                                slot,
                                game_mode,
                                table.as_deref(),
                                vanilla_requests.is_some(),
                                fallback_source.map(|s| s.0),
                                &mut commands,
                            );
                            assert!(ok, "place_equipment_in_slot failed for slot {slot}");
                        }
                        None => {
                            let ok = sector0_server::equipment_items::clear_equipment_slot(
                                player,
                                slot as u8,
                                game_mode,
                                table.is_some(),
                                vanilla_requests.is_some(),
                                fallback_source.map(|s| s.0),
                                &mut commands,
                            );
                            assert!(ok, "clear_equipment_slot failed for slot {slot}");
                        }
                    }
                },
            )
            .expect("set_slot_raw system runs");
        self.ticks_all(1);
    }

    fn fill_empty_main_slots_with_radio(&mut self, player: Entity) {
        let world = self.dim_world();
        world
            .run_system_once(
                move |mut commands: bevy_ecs::prelude::Commands,
                      players: bevy_ecs::prelude::Query<(&Slots, Option<&PlayerGameMode>)>,
                      table: Option<bevy_ecs::prelude::Res<ItemTable>>,
                      vanilla_requests: Option<bevy_ecs::prelude::Res<VanillaInventoryRequests>>,
                      fallback_source: Option<bevy_ecs::prelude::Res<EquipmentRequestSource>>| {
                    let (slots, game_mode) = players.get(player).expect("player has Slots");
                    for idx in 0..36_u16 {
                        if slots.get(usize::from(idx)).is_none() {
                            let ok = sector0_server::equipment_items::place_equipment_in_slot(
                                player,
                                ITEM_ID_TACTICAL_RADIO,
                                idx,
                                game_mode,
                                table.as_deref(),
                                vanilla_requests.is_some(),
                                fallback_source.as_ref().map(|s| s.0),
                                &mut commands,
                            );
                            assert!(ok, "fill slot {idx} failed");
                        }
                    }
                },
            )
            .expect("fill_empty_main_slots_with_radio system runs");
        self.ticks_all(1);
    }

    fn slot_equipment(&mut self, player: Entity, slot: usize) -> Option<&'static str> {
        let world = self.dim_world();
        let slots = world.get::<Slots>(player)?;
        let stack = slots.get(slot)?;
        let data = world.get::<CustomData>(stack)?;
        stack_equipment_id_from_custom_data(data)
    }

    fn held_equipment(&mut self, player: Entity) -> Option<&'static str> {
        let world = self.dim_world();
        world
            .run_system_once(
                move |players: bevy_ecs::prelude::Query<(&Slots, Option<&Selected>)>,
                      mut stacks: Stacks| {
                    let Ok((slots, selected)) = players.get(player) else {
                        return None;
                    };
                    player_held_equipment(slots, selected, &mut stacks)
                },
            )
            .expect("held equipment query runs")
    }

    fn has_equipment(&mut self, player: Entity, item_id: &str) -> bool {
        let item_id = item_id.to_owned();
        let world = self.dim_world();
        world
            .run_system_once(
                move |players: bevy_ecs::prelude::Query<&Slots>, mut stacks: Stacks| {
                    let Ok(slots) = players.get(player) else {
                        return false;
                    };
                    player_has_equipment(slots, &mut stacks, &item_id)
                },
            )
            .expect("has equipment query runs")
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

fn latest_ew_sync(
    packets: &[OutboundPlayerPacket],
) -> Option<sector0_protocol::messages::EwJammerRadioSyncMsg> {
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

fn mg_bullet_shell(id: &str, caliber_mm: f32) -> ShellDef {
    ShellDef {
        id: id.to_owned(),
        display_name: id.to_owned(),
        kind: ShellKind::Bullet,
        caliber_mm,
        mass_kg: if caliber_mm > 10.0 { 0.046 } else { 0.0095 },
        muzzle_velocity_mps: 850.0,
        pen_0deg_mm: if caliber_mm > 10.0 { 28.0 } else { 11.0 },
        pen_60deg_mm: if caliber_mm > 10.0 { 12.0 } else { 4.0 },
        normalization_deg: 2.0,
        ricochet_start_deg: 72.0,
        ricochet_guaranteed_deg: 82.0,
        explosive_mass_kg: 0.0,
        blast_radius_m: 0.0,
        spall_cone_deg: 0.0,
        spall_rays: 0,
        drag_coeff: 0.0002,
        max_flight_time_s: 6.0,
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
fn spawned_player_receives_tactical_radio_in_slot_0_and_can_receive_jammer() {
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

    // 1) Auto-granted tactical_radio in slot 0 with exact NBT tag, MaxStackSize(1), CustomName, and marker.
    assert_eq!(server.held_equipment(player), Some(ITEM_ID_TACTICAL_RADIO));
    assert!(server.has_equipment(player, ITEM_ID_TACTICAL_RADIO));
    assert!(!server.has_equipment(player, ITEM_ID_EW_JAMMER_DOME));

    {
        let world = server.dim_world();
        assert!(world.get::<SpawnedEquipmentGranted>(player).is_some());
        let slots = world.get::<Slots>(player).expect("player has Slots");
        let stack0 = slots.get(0).expect("slot 0 occupied by tactical_radio");
        let data = world.get::<CustomData>(stack0).expect("CustomData present");
        assert_eq!(
            data.0.get_string(SECTOR0_ITEM_TAG_KEY),
            Some(ITEM_ID_TACTICAL_RADIO)
        );
        let max_stack = world
            .get::<MaxStackSize>(stack0)
            .expect("MaxStackSize present");
        assert_eq!(max_stack.0, 1);
        let item_name = world.get::<ItemName>(stack0).expect("ItemName present");
        assert_eq!(
            item_name.0,
            Text::translate("item.sector0.tactical_radio", Vec::new())
        );
        let item_model = world.get::<ItemModel>(stack0).expect("ItemModel present");
        assert_eq!(item_model.get(), rl!("sector0:tactical_radio"));
    }

    // 2) Duplicate prevention when allow_duplicate == false
    assert!(!server.give_item(player, ITEM_ID_TACTICAL_RADIO, None, false));

    // 3) Grant ew_jammer_dome into first empty slot (slot 1)
    assert!(server.give_item(player, ITEM_ID_EW_JAMMER_DOME, None, false));
    assert!(server.has_equipment(player, ITEM_ID_EW_JAMMER_DOME));
    assert!(!server.give_item(player, ITEM_ID_EW_JAMMER_DOME, None, false));

    {
        let world = server.dim_world();
        let slots = world.get::<Slots>(player).expect("player has Slots");
        let stack1 = slots.get(1).expect("slot 1 occupied by ew_jammer_dome");
        let data = world.get::<CustomData>(stack1).expect("CustomData present");
        assert_eq!(
            data.0.get_string(SECTOR0_ITEM_TAG_KEY),
            Some(ITEM_ID_EW_JAMMER_DOME)
        );
        assert_eq!(world.get::<MaxStackSize>(stack1).map(|m| m.0), Some(1));
        assert_eq!(
            world.get::<ItemName>(stack1).map(|c| &c.0),
            Some(&Text::translate("item.sector0.ew_jammer_dome", Vec::new()))
        );
        assert_eq!(
            world.get::<ItemModel>(stack1).map(ItemModel::get),
            Some(rl!("sector0:ew_jammer_dome"))
        );
    }

    // 4) Switching active hotbar slot updates player_held_equipment()
    server.select_slot(player, 1);
    assert_eq!(server.held_equipment(player), Some(ITEM_ID_EW_JAMMER_DOME));

    // 5) build_equipment_stack standalone builder sanity
    let radio_stack = build_equipment_stack(ITEM_ID_TACTICAL_RADIO);
    let jammer_stack = build_equipment_stack(ITEM_ID_EW_JAMMER_DOME);
    assert_ne!(radio_stack.kind(), jammer_stack.kind());
}

#[test]
fn holding_ew_jammer_blocks_vehicle_boarding_until_mounted_or_stowed() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let abrams_pos = GlamDVec3::new(0.0, ground_y, 8.0);
    let vid = server.spawn_vehicle("m1a2_sepv3_abrams", abrams_pos, 0.0, TEAM_FRIENDLY);
    server.ticks_all(1);

    let (_anchor, session) = server.join_player_facing(
        OPERATOR_UUID,
        "Operator",
        DVec3::new(2.6, ground_y, 8.0),
        90.0,
        0.0,
    );
    let player = server.player_entity(session);
    assert!(server.give_item(player, ITEM_ID_EW_JAMMER_DOME, Some(1), false));
    server.select_slot(player, 1);
    assert_eq!(server.held_equipment(player), Some(ITEM_ID_EW_JAMMER_DOME));

    // 1) Boarding while holding ew_jammer_dome must be BLOCKED
    server.send_sector0(
        session,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(1);
    assert!(
        server.dim_world().get::<VehicleOccupant>(player).is_none(),
        "holding ew_jammer_dome must block vehicle boarding"
    );

    // 2) Stowing by switching to slot 0 unblocks boarding
    server.select_slot(player, 0);
    server.send_sector0(
        session,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(1);
    assert!(
        server.dim_world().get::<VehicleOccupant>(player).is_some(),
        "stowing ew_jammer_dome must allow boarding"
    );

    // Exit seat, select jammer slot again, confirm blocked, then mount on vehicle -> boarding allowed!
    server.send_sector0(
        session,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Exit,
            vehicle_id: vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(1);
    server.select_slot(player, 1);

    server.send_sector0(
        session,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(1);
    assert!(server.dim_world().get::<VehicleOccupant>(player).is_none());

    // Mount ew_jammer_dome onto Abrams hull side from realistic eye position within reach
    let eye = DVec3::new(2.6, ground_y + 1.62, 8.0);
    server.send_sector0(
        session,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 0, // AttachVehicle
            target_jammer_id: 0,
            vehicle_id: vid,
            eye_pos: eye.to_array(),
            look_dir: [-1.0, 0.0, 0.0],
        }),
    );
    let pkts = server.ticks_all(1);
    assert_eq!(server.held_equipment(player), None);
    let vs = latest_vehicle_state(&pkts, vid).expect("VehicleState emitted");
    assert_ne!(vs.ext_flags & EXT_FLAG_EW_JAMMER_MOUNTED, 0);

    // Boarding now succeeds
    server.send_sector0(
        session,
        &ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::Enter,
            vehicle_id: vid,
            seat_id: "driver_main".into(),
        }),
    );
    server.ticks_all(1);
    assert!(
        server.dim_world().get::<VehicleOccupant>(player).is_some(),
        "mounting ew_jammer_dome frees hands and allows boarding"
    );
}

#[test]
fn mount_ew_jammer_on_any_vehicle_grants_generator_power_and_tracks_bone() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let abrams_pos = GlamDVec3::new(0.0, ground_y, 8.0);
    let grad_pos = GlamDVec3::new(10.0, ground_y, 8.0);
    let abrams_id = server.spawn_vehicle("m1a2_sepv3_abrams", abrams_pos, 0.0, TEAM_FRIENDLY);
    let grad_id = server.spawn_vehicle("bm21_grad", grad_pos, 0.0, TEAM_FRIENDLY);
    server.ticks_all(1);

    let (_anchor, session) = server.join_player_facing(
        OPERATOR_UUID,
        "Operator",
        DVec3::new(2.2, ground_y, 8.8),
        90.0,
        0.0,
    );
    let player = server.player_entity(session);

    // 1) Mount 1st jammer onto Abrams turret side (off turret pivot so rotation swings it)
    assert!(server.give_item(player, ITEM_ID_EW_JAMMER_DOME, Some(1), true));
    server.select_slot(player, 1);
    let eye_abrams_turret = DVec3::new(2.2, ground_y + 1.62, 8.8);
    server.send_sector0(
        session,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 0,
            target_jammer_id: 0,
            vehicle_id: abrams_id,
            eye_pos: eye_abrams_turret.to_array(),
            look_dir: [-0.90, 0.436, 0.0],
        }),
    );
    let pkts = server.ticks_all(1);
    let sync = latest_ew_sync(&pkts).expect("EwJammerRadioSync emitted");
    assert_eq!(sync.jammers.len(), 1);
    let j1 = &sync.jammers[0];
    assert_eq!(j1.attach_vehicle_id, abrams_id);
    assert!(
        j1.attach_bone.contains("turret") || j1.attach_bone == "bustle",
        "expected turret-subtree bone, got {}",
        j1.attach_bone
    );
    assert!(
        j1.battery_ratio < 0.0,
        "healthy vehicle engine grants infinite generator power (battery_ratio = -1.0), got {}",
        j1.battery_ratio
    );
    let j1_id = j1.jammer_id;

    // Activate j1 in UavOnly mode and verify active_emitters & query_uav_jamming
    server.send_sector0(
        session,
        &ClientMessage::EwJammerConfig(EwJammerConfigMsg {
            jammer_id: j1_id,
            active: true,
            jam_mode: 0, // UavOnly
            center_freq_khz: STATION_88_KHZ,
            bandwidth_khz: 0,
        }),
    );
    server.ticks_all(1);
    {
        let world = server.dim_world();
        let reg = world.resource::<EwJammerRegistry>();
        assert_eq!(reg.active_emitters().len(), 1);
        let uav_j = reg.query_uav_jamming(
            abrams_pos + GlamDVec3::new(0.0, 10.0, 0.0),
            TEAM_ENEMY,
            |_, _| 0,
        );
        assert!(uav_j > 0.0, "active UavOnly jammer must jam enemy UAV");
    }

    // 2) Rotate Abrams turret cleanly and verify bone tracking, then move chassis forward
    let before_pos = {
        let pkts = server.ticks_all(1);
        latest_ew_sync(&pkts).unwrap().jammers[0].pos
    };
    {
        let world = server.dim_world();
        let abrams_ent = *world.resource::<VehicleIndex>().0.get(&abrams_id).unwrap();
        let mut v = world.get_mut::<Vehicle>(abrams_ent).unwrap();
        v.turret.yaw_rad = FRAC_PI_2;
    }
    let pkts_rot = server.ticks_all(1);
    let rotated_pos = latest_ew_sync(&pkts_rot).unwrap().jammers[0].pos;
    let rot_shift = GlamDVec3::from_array(rotated_pos).distance(GlamDVec3::from_array(before_pos));
    assert!(
        rot_shift > 0.5,
        "mounted jammer world pos must follow pure turret bone rotation: before={before_pos:?}, rotated={rotated_pos:?}"
    );
    {
        let world = server.dim_world();
        let abrams_ent = *world.resource::<VehicleIndex>().0.get(&abrams_id).unwrap();
        let mut v = world.get_mut::<Vehicle>(abrams_ent).unwrap();
        v.chassis.pos.z -= 4.0;
    }
    let pkts = server.ticks_all(1);
    let after_pos = latest_ew_sync(&pkts).unwrap().jammers[0].pos;
    assert!(
        (after_pos[2] - rotated_pos[2]).abs() > 3.5,
        "mounted jammer world pos must follow chassis movement: rotated={rotated_pos:?}, after={after_pos:?}"
    );

    // 3) Mount 2nd jammer onto Abrams (max 2 per vehicle), then 3rd attempt must be REJECTED
    {
        let world = server.dim_world();
        world.get_mut::<Transform>(player).unwrap().translation = DVec3::new(2.2, ground_y, 4.0);
    }
    assert!(server.give_item(player, ITEM_ID_EW_JAMMER_DOME, Some(1), true));
    server.select_slot(player, 1);
    let eye_abrams_2 = DVec3::new(2.2, ground_y + 1.62, 4.0);
    server.send_sector0(
        session,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 0,
            target_jammer_id: 0,
            vehicle_id: abrams_id,
            eye_pos: eye_abrams_2.to_array(),
            look_dir: [-0.90, -0.436, 0.0],
        }),
    );
    server.ticks_all(1);
    assert_eq!(server.held_equipment(player), None);

    // 3rd attempt on same Abrams must be rejected and leave item in hand
    assert!(server.give_item(player, ITEM_ID_EW_JAMMER_DOME, Some(1), true));
    server.select_slot(player, 1);
    server.send_sector0(
        session,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 0,
            target_jammer_id: 0,
            vehicle_id: abrams_id,
            eye_pos: eye_abrams_2.to_array(),
            look_dir: [-0.90, -0.436, 0.0],
        }),
    );
    server.ticks_all(1);
    assert_eq!(
        server.held_equipment(player),
        Some(ITEM_ID_EW_JAMMER_DOME),
        "3rd jammer on same vehicle must be rejected"
    );

    // 4) Mount that 3rd jammer onto BM-21 Grad cab (`cab` bone)
    {
        let world = server.dim_world();
        world.get_mut::<Transform>(player).unwrap().translation = DVec3::new(10.0, ground_y, 5.5);
    }
    let grad_cab_eye = DVec3::new(10.0, ground_y + 1.62, 5.5);
    server.send_sector0(
        session,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 0,
            target_jammer_id: 0,
            vehicle_id: grad_id,
            eye_pos: grad_cab_eye.to_array(),
            look_dir: [0.0, 0.1, 0.995],
        }),
    );
    let pkts = server.ticks_all(1);
    let sync = latest_ew_sync(&pkts).expect("EwJammerRadioSync emitted");
    let grad_jammer = sync
        .jammers
        .iter()
        .find(|j| j.attach_vehicle_id == grad_id)
        .expect("jammer mounted on Grad");
    assert_eq!(grad_jammer.attach_bone, "cab");
    let grad_jammer_id = grad_jammer.jammer_id;
    let grad_vs = latest_vehicle_state(&pkts, grad_id).expect("Grad VehicleState");
    assert_ne!(grad_vs.ext_flags & EXT_FLAG_EW_JAMMER_MOUNTED, 0);

    // 5) Destroy Abrams engine -> switches to 240 s backup battery (`battery_ratio >= 0.0 && <= 1.0`) and drains
    {
        let world = server.dim_world();
        let abrams_ent = *world.resource::<VehicleIndex>().0.get(&abrams_id).unwrap();
        let mut v = world.get_mut::<Vehicle>(abrams_ent).unwrap();
        for m in &mut v.damage.modules {
            if m.kind == ModuleKind::Engine {
                m.hp = 0.0;
                m.destroyed = true;
            }
        }
    }
    let pkts_after_disable = server.ticks_all(20); // 1.0 s elapsed
    let sync_disabled = latest_ew_sync(&pkts_after_disable).unwrap();
    let j1_backup = sync_disabled
        .jammers
        .iter()
        .find(|j| j.jammer_id == j1_id)
        .unwrap();
    assert!(
        j1_backup.battery_ratio > 0.95 && j1_backup.battery_ratio < 1.0,
        "engine-disabled mounted jammer must drain 240s backup battery; got {}",
        j1_backup.battery_ratio
    );

    // 5b) Detach vehicle-mounted jammer from Abrams even at roof reach (3.5 m > 3.2 m ground reach).
    {
        let j1_pos = server
            .dim_world()
            .resource::<EwJammerRegistry>()
            .get_jammer(j1_id)
            .expect("j1 still mounted")
            .pos;
        let stand_far = DVec3::new(j1_pos.x + 3.4, ground_y, j1_pos.z);
        let world = server.dim_world();
        world.get_mut::<Transform>(player).unwrap().translation = stand_far;
        let eye_detach = GlamDVec3::new(stand_far.x, ground_y + 1.62, stand_far.z);
        let look_to_j1 = (j1_pos - eye_detach).as_vec3().normalize();
        server.send_sector0(
            session,
            &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
                action: 2, // PickUp / detach from vehicle
                target_jammer_id: j1_id,
                vehicle_id: 0,
                eye_pos: eye_detach.to_array(),
                look_dir: look_to_j1.to_array(),
            }),
        );
    }
    server.ticks_all(1);
    assert!(
        server
            .dim_world()
            .resource::<EwJammerRegistry>()
            .get_jammer(j1_id)
            .is_none(),
        "vehicle-mounted EW jammer must detach cleanly at full mount reach (<= 4.2 m)"
    );

    // 6) Despawn Grad -> Grad's mounted jammer despawns cleanly
    {
        let world = server.dim_world();
        let grad_ent = *world.resource::<VehicleIndex>().0.get(&grad_id).unwrap();
        world.resource_mut::<VehicleIndex>().0.remove(&grad_id);
        world.despawn(grad_ent);
    }
    let pkts_despawn = server.ticks_all(1);
    let sync_despawn = latest_ew_sync(&pkts_despawn).unwrap();
    assert!(
        sync_despawn
            .jammers
            .iter()
            .all(|j| j.jammer_id != grad_jammer_id && j.attach_vehicle_id != grad_id),
        "jammer on despawned vehicle must despawn cleanly"
    );
}

#[test]
fn enemy_gunfire_destroys_mounted_jammer_at_60_hp_and_clears_jamming() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let target_pos = GlamDVec3::new(0.0, ground_y, -20.0);
    let target_id = server.spawn_vehicle("m1a2_sepv3_abrams", target_pos, 0.0, TEAM_ENEMY);
    server.ticks_all(1);

    let (_anchor, session) = server.join_player_facing(
        OPERATOR_UUID,
        "Operator",
        DVec3::new(-2.2, ground_y, -20.0),
        -90.0,
        0.0,
    );
    let player = server.player_entity(session);
    assert!(server.give_item(player, ITEM_ID_EW_JAMMER_DOME, Some(1), false));
    server.select_slot(player, 1);

    // Mount jammer on target Abrams -X side from realistic eye position within reach
    let eye = DVec3::new(-2.2, ground_y + 1.62, -20.0);
    server.send_sector0(
        session,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 0,
            target_jammer_id: 0,
            vehicle_id: target_id,
            eye_pos: eye.to_array(),
            look_dir: [0.90, 0.436, 0.0],
        }),
    );
    let pkts = server.ticks_all(1);
    let jammer_entry = latest_ew_sync(&pkts)
        .and_then(|s| s.jammers.into_iter().next())
        .expect("jammer mounted");
    let jammer_id = jammer_entry.jammer_id;
    let obb_center = server
        .dim_world()
        .resource::<EwJammerRegistry>()
        .get_jammer(jammer_id)
        .expect("mounted jammer present")
        .obb()
        .center;

    // Activate in RadioNarrow mode at 88.0 MHz (operator stands 2.2 m off-center, <= 3.6 m)
    server.send_sector0(
        session,
        &ClientMessage::EwJammerConfig(EwJammerConfigMsg {
            jammer_id,
            active: true,
            jam_mode: 1, // RadioNarrow
            center_freq_khz: STATION_88_KHZ,
            bandwidth_khz: 500,
        }),
    );
    server.ticks_all(1);
    assert_eq!(
        server
            .dim_world()
            .resource::<EwJammerRegistry>()
            .active_emitters()
            .len(),
        1
    );

    // Fire 3x 7.62 mm bullets (20 HP each -> 60 HP total) horizontally through the jammer OBB center
    let shell_762 = mg_bullet_shell("762x51_m80", 7.62);
    for hit_num in 1_u64..=3 {
        let mut req = PendingProjectileSpawn::from_shell(
            999,
            None,
            shell_762.clone(),
            obb_center + GlamDVec3::new(-6.0, 0.0, 0.0),
            GlamDVec3::X,
            hit_num,
        );
        req.owner_team_id = TEAM_FRIENDLY;
        server.dim_world().write_message(req);
        let pkts = server.ticks_all(1);
        let sync = latest_ew_sync(&pkts).expect("EwJammerRadioSync emitted");
        let entry = sync
            .jammers
            .iter()
            .find(|j| j.jammer_id == jammer_id)
            .expect("jammer entry present on hit tick");
        if hit_num < 3 {
            assert!(
                !entry.just_destroyed,
                "hit {hit_num} should not destroy jammer yet"
            );
            assert!(entry.active);
            let expected_hp_ratio = (60.0 - 20.0 * hit_num as f32) / 60.0;
            assert!((entry.hp_ratio - expected_hp_ratio).abs() < 0.02);
        } else {
            assert!(
                entry.just_destroyed,
                "3rd 7.62mm hit (60 HP) must destroy jammer"
            );
            assert!(!entry.active);
            assert_eq!(entry.hp_ratio, 0.0);
        }
    }

    // Active emitters must be empty immediately and VehicleState clears EXT_FLAG_EW_JAMMER_MOUNTED on next tick
    assert!(
        server
            .dim_world()
            .resource::<EwJammerRegistry>()
            .active_emitters()
            .is_empty()
    );
    let pkts_next = server.ticks_all(1);
    let sync_next = latest_ew_sync(&pkts_next).expect("EwJammerRadioSync emitted");
    assert!(
        sync_next.jammers.iter().all(|j| j.jammer_id != jammer_id),
        "destroyed jammer must be removed on the tick after just_destroyed sync"
    );
    let vs_next = latest_vehicle_state(&pkts_next, target_id).expect("VehicleState emitted");
    assert_eq!(
        vs_next.ext_flags & EXT_FLAG_EW_JAMMER_MOUNTED,
        0,
        "EXT_FLAG_EW_JAMMER_MOUNTED must clear after jammer destruction"
    );

    // Move operator to z = -17.0 clear of Abrams before placing/shooting ground jammers
    {
        let world = server.dim_world();
        world.get_mut::<Transform>(player).unwrap().translation = DVec3::new(0.0, ground_y, -17.0);
    }

    // Also verify 2x 12.7 mm hits (45 HP each) and < 4.0 m ExplosionRequest instant-destroy (60 HP)
    assert!(server.give_item(player, ITEM_ID_EW_JAMMER_DOME, Some(1), true));
    server.select_slot(player, 1);
    server.send_sector0(
        session,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 1, // PlaceGround
            target_jammer_id: 0,
            vehicle_id: 0,
            eye_pos: [0.0, ground_y + 1.62, -17.0],
            look_dir: [0.0, -0.7, 0.714],
        }),
    );
    let pkts_g = server.ticks_all(1);
    let g_entry = latest_ew_sync(&pkts_g)
        .and_then(|s| s.jammers.into_iter().next())
        .expect("ground jammer placed");
    let g_id = g_entry.jammer_id;
    let g_center = GlamDVec3::from_array(g_entry.pos) + GlamDVec3::Y * 0.22;

    let shell_127 = mg_bullet_shell("127x99_m33", 12.7);
    for hit_num in 1..=2 {
        let req = PendingProjectileSpawn::from_shell(
            999,
            None,
            shell_127.clone(),
            g_center + GlamDVec3::new(-6.0, 0.0, 0.0),
            GlamDVec3::X,
            100 + hit_num,
        );
        server.dim_world().write_message(req);
        let pkts = server.ticks_all(1);
        let sync = latest_ew_sync(&pkts).unwrap();
        let entry = sync.jammers.iter().find(|j| j.jammer_id == g_id).unwrap();
        if hit_num == 1 {
            assert!(!entry.just_destroyed);
            assert!((entry.hp_ratio - 15.0 / 60.0).abs() < 0.02);
        } else {
            assert!(
                entry.just_destroyed,
                "2x 12.7mm (90 >= 60 HP) must destroy jammer"
            );
        }
    }
    server.ticks_all(1);

    // > 15.0 mm (23 mm) single-hit instant destroy (60 HP)
    assert!(server.give_item(player, ITEM_ID_EW_JAMMER_DOME, Some(1), true));
    server.select_slot(player, 1);
    server.send_sector0(
        session,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 1, // PlaceGround
            target_jammer_id: 0,
            vehicle_id: 0,
            eye_pos: [0.0, ground_y + 1.62, -17.0],
            look_dir: [0.0, -0.7, 0.714],
        }),
    );
    let pkts_23 = server.ticks_all(1);
    let j23_entry = latest_ew_sync(&pkts_23)
        .and_then(|s| s.jammers.into_iter().next())
        .expect("ground jammer placed for 23mm test");
    let j23_id = j23_entry.jammer_id;
    let j23_center = GlamDVec3::from_array(j23_entry.pos) + GlamDVec3::Y * 0.22;
    let shell_23 = mg_bullet_shell("23x115_api", 23.0);
    server
        .dim_world()
        .write_message(PendingProjectileSpawn::from_shell(
            999,
            None,
            shell_23,
            j23_center + GlamDVec3::new(-6.0, 0.0, 0.0),
            GlamDVec3::X,
            200,
        ));
    let pkts_23_hit = server.ticks_all(1);
    let sync_23 = latest_ew_sync(&pkts_23_hit).unwrap();
    let entry_23 = sync_23
        .jammers
        .iter()
        .find(|j| j.jammer_id == j23_id)
        .unwrap();
    assert!(
        entry_23.just_destroyed,
        "caliber > 15 mm must instant-destroy jammer"
    );
    server.ticks_all(1);

    // Blast 4..8 m linear falloff (25..60 HP) followed by < 4.0 m instant destroy
    assert!(server.give_item(player, ITEM_ID_EW_JAMMER_DOME, Some(1), true));
    server.select_slot(player, 1);
    server.send_sector0(
        session,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 1, // PlaceGround
            target_jammer_id: 0,
            vehicle_id: 0,
            eye_pos: [0.0, ground_y + 1.62, -17.0],
            look_dir: [0.0, -0.7, 0.714],
        }),
    );
    let pkts_b = server.ticks_all(1);
    let b_entry = latest_ew_sync(&pkts_b)
        .and_then(|s| s.jammers.into_iter().next())
        .expect("ground jammer placed for blast test");
    let b_id = b_entry.jammer_id;
    let b_center = GlamDVec3::from_array(b_entry.pos) + GlamDVec3::Y * 0.22;

    // Dist = 6.0 m -> linear falloff: 60 - 35 * (6 - 4)/4 = 42.5 HP (17.5 HP remaining)
    server.dim_world().write_message(ExplosionRequest {
        center: b_center + GlamDVec3::new(6.0, 0.0, 0.0),
        in_dir: glam::Vec3::NEG_Y,
        seed: 1,
        blast_power: 6.0,
        blast_radius_m: 6.0,
        max_crater_depth: 1,
        exclude_player: None,
        ..Default::default()
    });
    let pkts_far_blast = server.ticks_all(1);
    let entry_far_blast = latest_ew_sync(&pkts_far_blast)
        .unwrap()
        .jammers
        .into_iter()
        .find(|j| j.jammer_id == b_id)
        .unwrap();
    assert!(!entry_far_blast.just_destroyed);
    assert!(
        (entry_far_blast.hp_ratio - 17.5 / 60.0).abs() < 0.03,
        "blast at 6.0m must deal 42.5 HP (leaving ~0.292 hp_ratio), got {}",
        entry_far_blast.hp_ratio
    );

    server.dim_world().write_message(ExplosionRequest {
        center: b_center + GlamDVec3::new(2.5, 0.0, 0.0),
        in_dir: glam::Vec3::NEG_Y,
        seed: 2,
        blast_power: 6.0,
        blast_radius_m: 5.5,
        max_crater_depth: 3,
        exclude_player: None,
        ..Default::default()
    });
    let pkts_blast = server.ticks_all(1);
    let sync_blast = latest_ew_sync(&pkts_blast).unwrap();
    let entry_blast = sync_blast
        .jammers
        .iter()
        .find(|j| j.jammer_id == b_id)
        .unwrap();
    assert!(
        entry_blast.just_destroyed,
        "blast < 4.0 m must deal 60 HP instant destroy"
    );
}

#[test]
fn ground_deployed_battery_pickup_and_carried_disables_on_stow_or_downed() {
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
    assert!(server.give_item(player, ITEM_ID_EW_JAMMER_DOME, Some(1), false));
    server.select_slot(player, 1);

    // 1) ToggleCarried activates carried jammer
    server.send_sector0(
        session,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 3, // ToggleCarried
            target_jammer_id: 0,
            vehicle_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 12.0],
            look_dir: [0.0, 0.0, -1.0],
        }),
    );
    server.ticks_all(1);
    assert_eq!(
        server
            .dim_world()
            .resource::<EwJammerRegistry>()
            .active_emitters()
            .len(),
        1
    );

    // 2) Switching off jammer slot disables carried jammer
    server.select_slot(player, 0);
    assert!(
        server
            .dim_world()
            .resource::<EwJammerRegistry>()
            .active_emitters()
            .is_empty(),
        "switching off jammer slot must disable carried jammer"
    );

    // 3) Re-select, activate, and knock player Downed -> disables carried jammer
    server.select_slot(player, 1);
    server.send_sector0(
        session,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 3, // ToggleCarried
            target_jammer_id: 0,
            vehicle_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 12.0],
            look_dir: [0.0, 0.0, -1.0],
        }),
    );
    server.ticks_all(1);
    assert_eq!(
        server
            .dim_world()
            .resource::<EwJammerRegistry>()
            .active_emitters()
            .len(),
        1
    );

    server.dim_world().write_message(
        sector0_server::medical_plugin::PlayerMedicalDamageEvent::simple(
            player,
            sector0_medical::BodyZone::Thorax,
            85.0,
            sector0_medical::DamageCause::Ballistic,
            [0.0; 3],
        ),
    );
    server.ticks_all(2);
    assert!(
        matches!(
            server
                .dim_world()
                .get::<sector0_server::medical_plugin::PlayerMedical>(player)
                .map(|m| m.0.life_state),
            Some(sector0_medical::LifeState::Downed { .. })
        ),
        "player must be Downed after thorax trauma"
    );
    assert!(
        server
            .dim_world()
            .resource::<EwJammerRegistry>()
            .active_emitters()
            .is_empty(),
        "downed player must disable carried jammer"
    );

    // Restore player medical to Alive for ground deploy + pickup test
    {
        let world = server.dim_world();
        world
            .get_mut::<sector0_server::medical_plugin::PlayerMedical>(player)
            .unwrap()
            .0 = sector0_medical::PlayerMedicalState::new();
    }

    // 4) Place on flat ground within 3.2 m -> succeeds with 300s battery; far (> 3.2 m) rejected
    server.send_sector0(
        session,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 1, // PlaceGround (too far horizontally before hitting ground > 3.2m)
            target_jammer_id: 0,
            vehicle_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 12.0],
            look_dir: [0.0, -0.2, -0.98],
        }),
    );
    server.ticks_all(1);
    assert_eq!(
        server.held_equipment(player),
        Some(ITEM_ID_EW_JAMMER_DOME),
        "ground deploy > 3.2 m must be rejected"
    );

    server.send_sector0(
        session,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 1, // PlaceGround within 3.2 m
            target_jammer_id: 0,
            vehicle_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 12.0],
            look_dir: [0.0, -0.8, -0.6],
        }),
    );
    let pkts = server.ticks_all(1);
    assert_eq!(server.held_equipment(player), None);
    let g = latest_ew_sync(&pkts)
        .unwrap()
        .jammers
        .into_iter()
        .next()
        .unwrap();
    let g_id = g.jammer_id;

    // Config within 3.6 m activates it; drains 300s battery over 20 ticks (1.0 s)
    server.send_sector0(
        session,
        &ClientMessage::EwJammerConfig(EwJammerConfigMsg {
            jammer_id: g_id,
            active: true,
            jam_mode: 2, // RadioWide
            center_freq_khz: STATION_88_KHZ,
            bandwidth_khz: 12_000,
        }),
    );
    let pkts_drain = server.ticks_all(20);
    let g_drained = latest_ew_sync(&pkts_drain)
        .unwrap()
        .jammers
        .into_iter()
        .find(|j| j.jammer_id == g_id)
        .unwrap();
    assert!(
        g_drained.battery_ratio > 0.99 && g_drained.battery_ratio < 1.0,
        "ground jammer must drain 300s battery; got {}",
        g_drained.battery_ratio
    );

    // 5) Config from > 3.6 m is rejected
    {
        let world = server.dim_world();
        world.get_mut::<Transform>(player).unwrap().translation = DVec3::new(0.0, ground_y, 20.0);
    }
    server.send_sector0(
        session,
        &ClientMessage::EwJammerConfig(EwJammerConfigMsg {
            jammer_id: g_id,
            active: false,
            jam_mode: 2,
            center_freq_khz: STATION_88_KHZ,
            bandwidth_khz: 12_000,
        }),
    );
    server.ticks_all(1);
    assert_eq!(
        server
            .dim_world()
            .resource::<EwJammerRegistry>()
            .active_emitters()
            .len(),
        1,
        "EwJammerConfig from > 3.6 m must be rejected"
    );
    {
        let world = server.dim_world();
        world.get_mut::<Transform>(player).unwrap().translation = DVec3::new(0.0, ground_y, 12.0);
    }
    server.send_sector0(
        session,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 2, // PickUp within 3.2 m
            target_jammer_id: g_id,
            vehicle_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 12.0],
            look_dir: [0.0, -0.8, -0.6],
        }),
    );
    let pkts_pick = server.ticks_all(1);
    assert!(
        latest_ew_sync(&pkts_pick).is_none_or(|s| s.jammers.iter().all(|j| j.jammer_id != g_id)),
        "picked up jammer must be removed from world"
    );
    assert!(
        server.has_equipment(player, ITEM_ID_EW_JAMMER_DOME),
        "picked up jammer must return to player inventory"
    );
}

#[test]
fn spoofed_far_eye_pos_is_rejected_across_mount_actions() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let vid = server.spawn_vehicle(
        "m1a2_sepv3_abrams",
        GlamDVec3::new(0.0, ground_y, -20.0),
        0.0,
        TEAM_FRIENDLY,
    );
    server.ticks_all(1);

    let (_anchor, session) = server.join_player_facing(
        OPERATOR_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 12.0),
        180.0,
        0.0,
    );
    let player = server.player_entity(session);

    // Place one legitimate ground jammer at z = 12.0 while nearby, then walk 30 m away.
    assert!(server.give_item(player, ITEM_ID_EW_JAMMER_DOME, Some(1), true));
    server.select_slot(player, 1);
    server.send_sector0(
        session,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 1, // PlaceGround at local player pos
            target_jammer_id: 0,
            vehicle_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 12.0],
            look_dir: [0.0, -0.8, -0.6],
        }),
    );
    let pkts = server.ticks_all(1);
    let far_ground_id = latest_ew_sync(&pkts)
        .and_then(|s| s.jammers.into_iter().next())
        .expect("initial ground jammer placed")
        .jammer_id;

    // Move player far away (z = -17.0 is 29 m from far_ground_id, and 3 m from Abrams at -20).
    // Now test spoofed eye_pos > 2.5 m from player's Transform for AttachVehicle, PlaceGround, and PickUp:
    {
        let world = server.dim_world();
        world.get_mut::<Transform>(player).unwrap().translation = DVec3::new(0.0, ground_y, 24.0);
    }
    assert!(server.give_item(player, ITEM_ID_EW_JAMMER_DOME, Some(1), true));
    server.select_slot(player, 1);

    // 1) Spoofed AttachVehicle near distant Abrams while standing at z = 24.0
    server.send_sector0(
        session,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 0, // AttachVehicle
            target_jammer_id: 0,
            vehicle_id: vid,
            eye_pos: [-2.2, ground_y + 1.62, -20.0],
            look_dir: [0.90, 0.436, 0.0],
        }),
    );
    // 2) Spoofed PlaceGround at z = -17.0 while standing at z = 24.0
    server.send_sector0(
        session,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 1, // PlaceGround
            target_jammer_id: 0,
            vehicle_id: 0,
            eye_pos: [0.0, ground_y + 1.62, -17.0],
            look_dir: [0.0, -0.8, 0.6],
        }),
    );
    // 3) Spoofed PickUp by ID AND by raycast while standing at z = 24.0
    server.send_sector0(
        session,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 2, // PickUp by id
            target_jammer_id: far_ground_id,
            vehicle_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 12.0],
            look_dir: [0.0, -0.8, -0.6],
        }),
    );
    server.send_sector0(
        session,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 2, // PickUp by raycast
            target_jammer_id: 0,
            vehicle_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 12.0],
            look_dir: [0.0, -0.8, -0.6],
        }),
    );
    server.ticks_all(1);

    // Player keeps their held jammer, nothing mounted onto Abrams, far_ground_id was not stolen.
    assert_eq!(server.held_equipment(player), Some(ITEM_ID_EW_JAMMER_DOME));
    let reg = server.dim_world().resource::<EwJammerRegistry>();
    assert_eq!(reg.vehicle_mounted_count(vid), 0);
    assert!(reg.get_jammer(far_ground_id).is_some());
    assert_eq!(
        reg.jammers()
            .iter()
            .filter(|j| j.placement == sector0_radio::PlacementMode::GroundDeployed)
            .count(),
        1
    );
}

#[test]
fn same_tick_packet_burst_prevents_duplication_and_full_inventory_pickup_loss() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let vid = server.spawn_vehicle(
        "m1a2_sepv3_abrams",
        GlamDVec3::new(0.0, ground_y, 8.0),
        0.0,
        TEAM_FRIENDLY,
    );
    server.ticks_all(1);

    let (_anchor, session) = server.join_player_facing(
        OPERATOR_UUID,
        "Operator",
        DVec3::new(2.2, ground_y, 8.0),
        90.0,
        0.0,
    );
    let player = server.player_entity(session);

    // A) Two same-tick AttachVehicle packets from ONE held jammer must spawn ONLY 1 jammer.
    assert!(server.give_item(player, ITEM_ID_EW_JAMMER_DOME, Some(1), false));
    server.select_slot(player, 1);
    for _ in 0..2 {
        server.send_sector0(
            session,
            &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
                action: 0, // AttachVehicle
                target_jammer_id: 0,
                vehicle_id: vid,
                eye_pos: [2.2, ground_y + 1.62, 8.0],
                look_dir: [-1.0, 0.0, 0.0],
            }),
        );
    }
    server.ticks_all(1);
    assert_eq!(server.held_equipment(player), None);
    assert_eq!(
        server
            .dim_world()
            .resource::<EwJammerRegistry>()
            .vehicle_mounted_count(vid),
        1,
        "two same-tick AttachVehicle packets must not duplicate 1 item into 2 jammers"
    );

    // B) Two same-tick PlaceGround packets from ONE held jammer must spawn ONLY 1 ground jammer.
    {
        let world = server.dim_world();
        world.get_mut::<Transform>(player).unwrap().translation = DVec3::new(0.0, ground_y, 16.0);
    }
    assert!(server.give_item(player, ITEM_ID_EW_JAMMER_DOME, Some(1), false));
    server.select_slot(player, 1);
    for _ in 0..2 {
        server.send_sector0(
            session,
            &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
                action: 1, // PlaceGround
                target_jammer_id: 0,
                vehicle_id: 0,
                eye_pos: [0.0, ground_y + 1.62, 16.0],
                look_dir: [0.0, -0.8, -0.6],
            }),
        );
    }
    server.ticks_all(1);
    assert_eq!(server.held_equipment(player), None);
    let ground_ids: Vec<u32> = server
        .dim_world()
        .resource::<EwJammerRegistry>()
        .jammers()
        .iter()
        .filter(|j| j.placement == sector0_radio::PlacementMode::GroundDeployed)
        .map(|j| j.jammer_id)
        .collect();
    assert_eq!(
        ground_ids.len(),
        1,
        "two same-tick PlaceGround packets must not duplicate 1 item into 2 ground jammers"
    );
    let g1_id = ground_ids[0];

    // Deploy a 2nd ground jammer nearby so two ground jammers exist within <= 3.2 m for pickup tests.
    assert!(server.give_item(player, ITEM_ID_EW_JAMMER_DOME, Some(1), false));
    server.select_slot(player, 1);
    server.send_sector0(
        session,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 1, // PlaceGround
            target_jammer_id: 0,
            vehicle_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 16.0],
            look_dir: [0.3, -0.8, -0.52],
        }),
    );
    server.ticks_all(1);
    let ground_ids_two: Vec<u32> = server
        .dim_world()
        .resource::<EwJammerRegistry>()
        .jammers()
        .iter()
        .filter(|j| j.placement == sector0_radio::PlacementMode::GroundDeployed)
        .map(|j| j.jammer_id)
        .collect();
    assert_eq!(ground_ids_two.len(), 2);
    let g2_id = ground_ids_two
        .into_iter()
        .find(|&id| id != g1_id)
        .expect("second ground jammer exists");

    // C) ACTION_PICK_UP with completely full 0..36 inventory must NOT delete the world jammer.
    server.fill_empty_main_slots_with_radio(player);
    assert!(
        (0..36).all(|s| server.slot_equipment(player, s) == Some(ITEM_ID_TACTICAL_RADIO)),
        "all 36 main slots filled"
    );
    server.send_sector0(
        session,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 2, // PickUp g1
            target_jammer_id: g1_id,
            vehicle_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 16.0],
            look_dir: [0.0, -0.8, -0.6],
        }),
    );
    server.ticks_all(1);
    assert!(
        server
            .dim_world()
            .resource::<EwJammerRegistry>()
            .get_jammer(g1_id)
            .is_some(),
        "PickUp with full inventory must not delete the world jammer"
    );

    // D) Two same-tick PickUp packets when ONLY 1 slot (slot 1) is free: 1st succeeds, 2nd stays in world.
    server.set_slot_raw(player, 1, None);
    server.select_slot(player, 1);
    server.send_sector0(
        session,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 2, // PickUp g1 -> fills slot 1
            target_jammer_id: g1_id,
            vehicle_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 16.0],
            look_dir: [0.0, -0.8, -0.6],
        }),
    );
    server.send_sector0(
        session,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 2, // PickUp g2 -> must fail cleanly since slot 1 was taken in same tick
            target_jammer_id: g2_id,
            vehicle_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 16.0],
            look_dir: [0.3, -0.8, -0.52],
        }),
    );
    server.ticks_all(1);
    assert_eq!(
        server.slot_equipment(player, 1),
        Some(ITEM_ID_EW_JAMMER_DOME)
    );
    {
        let reg = server.dim_world().resource::<EwJammerRegistry>();
        assert!(reg.get_jammer(g1_id).is_none(), "g1 picked up into slot 1");
        assert!(
            reg.get_jammer(g2_id).is_some(),
            "g2 must NOT be overwritten/deleted when only 1 slot was open"
        );
    }

    // E) Two same-tick PickUp packets when 2 slots (slots 1 and 2) are free place into distinct slots.
    server.set_slot_raw(player, 1, None);
    server.set_slot_raw(player, 2, None);
    server.select_slot(player, 1);
    // Re-place the picked-up jammer from earlier test or deploy a fresh one alongside g2
    assert!(server.give_item(player, ITEM_ID_EW_JAMMER_DOME, Some(1), true));
    server.send_sector0(
        session,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 1, // PlaceGround into world again (frees slot 1)
            target_jammer_id: 0,
            vehicle_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 16.0],
            look_dir: [0.0, -0.8, -0.6],
        }),
    );
    server.ticks_all(1);
    let fresh_ids: Vec<u32> = server
        .dim_world()
        .resource::<EwJammerRegistry>()
        .jammers()
        .iter()
        .filter(|j| j.placement == sector0_radio::PlacementMode::GroundDeployed)
        .map(|j| j.jammer_id)
        .collect();
    assert_eq!(fresh_ids.len(), 2);
    server.send_sector0(
        session,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 2,
            target_jammer_id: fresh_ids[0],
            vehicle_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 16.0],
            look_dir: [0.0, -0.8, -0.6],
        }),
    );
    server.send_sector0(
        session,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 2,
            target_jammer_id: fresh_ids[1],
            vehicle_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 16.0],
            look_dir: [0.3, -0.8, -0.52],
        }),
    );
    server.ticks_all(1);
    assert_eq!(
        server.slot_equipment(player, 1),
        Some(ITEM_ID_EW_JAMMER_DOME)
    );
    assert_eq!(
        server.slot_equipment(player, 2),
        Some(ITEM_ID_EW_JAMMER_DOME)
    );
    let reg = server.dim_world().resource::<EwJammerRegistry>();
    assert!(reg.get_jammer(fresh_ids[0]).is_none());
    assert!(reg.get_jammer(fresh_ids[1]).is_none());
}

#[test]
fn player_without_slots_component_cannot_spawn_or_activate_jammer() {
    let mut server = TestServer::start();
    let ground_y = f64::from(GROUND_SURFACE_Y);
    let (_, session) = server.join_player_facing(
        OPERATOR_UUID,
        "Operator",
        DVec3::new(0.0, ground_y, 16.0),
        0.0,
        0.0,
    );
    let player = server.player_entity(session);
    let vid = server.spawn_vehicle(
        "bm21_grad",
        GlamDVec3::new(0.0, ground_y, 12.0),
        0.0,
        TEAM_FRIENDLY,
    );

    // Strip Slots component from player entity -> all carried/place/mount EW actions must fail CLOSED.
    server.dim_world().entity_mut(player).remove::<Slots>();
    server.ticks_all(1);

    server.send_sector0(
        session,
        &ClientMessage::EwJammerConfig(EwJammerConfigMsg {
            jammer_id: 0,
            active: true,
            jam_mode: 2,
            center_freq_khz: 88_000,
            bandwidth_khz: 24_000,
        }),
    );
    server.send_sector0(
        session,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 3, // ToggleCarried
            target_jammer_id: 0,
            vehicle_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 16.0],
            look_dir: [0.0, 0.0, -1.0],
        }),
    );
    server.send_sector0(
        session,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 1, // PlaceGround
            target_jammer_id: 0,
            vehicle_id: 0,
            eye_pos: [0.0, ground_y + 1.62, 16.0],
            look_dir: [0.0, -0.8, -0.6],
        }),
    );
    server.send_sector0(
        session,
        &ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: 0, // AttachVehicle
            target_jammer_id: 0,
            vehicle_id: vid,
            eye_pos: [0.0, ground_y + 1.62, 15.0],
            look_dir: [0.0, -0.2, -1.0],
        }),
    );
    server.ticks_all(2);

    let reg = server.dim_world().resource::<EwJammerRegistry>();
    assert!(
        reg.jammers().is_empty(),
        "player without Slots must not spawn or activate any jammer, found {:?}",
        reg.jammers().len()
    );
}
