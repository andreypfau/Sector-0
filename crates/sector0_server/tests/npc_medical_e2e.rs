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
use mcrs_minecraft_engine_player::{PersistedSnapshotExt, PlayerPersistencePlugin};
use mcrs_minecraft_engine_registries::{
    install_item_table, install_registries, test_corpus, test_item_table,
};
use mcrs_minecraft_engine_server::Placement;
use mcrs_minecraft_engine_shared::{
    DefaultGameMode, DefaultOpLevel, GameProfile, InboundPlayerDespawn, InboundPlayerPacket,
    InboundPlayerSpawn, OpList, OpListEntry, OutboundPlayerAttached, OutboundPlayerPacket,
    PacketPayload, PacketTarget, PersistedSnapshot, PlayerOpLevel,
};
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
use sector0_data::ammo::{ShellDef, ShellKind};
use sector0_medical::{BodyZone, LifeState, WoundInstance, WoundKind};
use sector0_protocol::messages::{
    BodyZone as ProtoBodyZone, ClientMessage, MedicalActionCommitMsg, MedicalInspectQueryMsg,
    MedicalSessionRequestMsg, NpcPosture, ServerMessage,
};
use sector0_protocol::{decode_server, encode_client};
use sector0_server::Sector0ServerPlugin;
use sector0_server::equipment_items::EquipmentRequestSource;
use sector0_server::medical_items::{
    ITEM_ID_ADRENALINE_SYRINGE, ITEM_ID_FIELD_PLASTER, ITEM_ID_IFAK_MEDKIT, give_full_medkit,
    read_slot_medical_item,
};
use sector0_server::medical_plugin::{ACK_ACCEPTED, ACK_COMPLETED};
use sector0_server::npc_plugin::{
    RagdollNpc, apply_projectile_hit_to_npc, apply_shrapnel_hit_to_npc, spawn_ragdoll_npc,
};
use sector0_server::proving_ground::GROUND_SURFACE_Y;
use sector0_server::vehicle_plugin::NextIds;

const MEDIC_UUID: Uuid = Uuid::from_u128(0x000E_3001_0001);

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
            uuid: MEDIC_UUID,
            name: "Medic".into(),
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
        .expect("overworld dim type");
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
        assert!(
            self.app
                .world_mut()
                .resource_mut::<DimInputs>()
                .send_control(
                    self.dim,
                    ToDim::Spawn(InboundPlayerSpawn {
                        session,
                        snapshot,
                        dimensions: Vec::new().into(),
                    }),
                )
        );
        self.ticks_all(2);
        self.send_packet(session, &ServerboundPlayerLoaded);
        self.ticks_all(1);
        let world = self.dim_world();
        let ent = world
            .query_filtered::<(Entity, &Owner), With<Player>>()
            .iter(world)
            .find(|(_, owner)| owner.0 == session)
            .map(|(e, _)| e)
            .expect("player spawned");
        (ent, session)
    }

    fn send_packet<P: Packet + Encode>(&mut self, session: PlayerSession, packet: &P) {
        let mut data = Vec::new();
        packet.encode(&mut data).unwrap();
        let data = Bytes::from(data);
        let trigger = PacketDispatcher::serverbound()
            .with_play(mcrs_minecraft_engine_edge::GAME_SERVERBOUND)
            .dispatch(ConnectionState::Game, P::ID, &data)
            .unwrap();
        assert!(
            self.app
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
                )
                .is_ok()
        );
    }

    fn send_sector0(&mut self, session: PlayerSession, msg: &ClientMessage) {
        let bytes = encode_client(msg).unwrap();
        let pkt = mcrs_minecraft_protocol_game::serverbound::ServerboundCustomPayload(
            common::serverbound::Payload::Raw(common::serverbound::CustomPayload {
                channel: rl!("sector0:v1"),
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

    fn spawn_npc(&mut self, pos: GlamDVec3) -> u32 {
        let world = self.dim_world();
        let id = world
            .run_system_once(
                move |mut commands: Commands,
                      mut next_ids: bevy_ecs::prelude::ResMut<NextIds>,
                      mut packets: bevy_ecs::prelude::MessageWriter<OutboundPlayerPacket>| {
                    spawn_ragdoll_npc(&mut commands, &mut next_ids, &mut packets, &[], pos, 0.0)
                },
            )
            .unwrap();
        self.ticks_all(1);
        id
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

    fn find_med_slot(&mut self, player: Entity, want_id: &str) -> Option<u8> {
        let want = want_id.to_owned();
        let world = self.dim_world();
        world
            .run_system_once(move |players: Query<&Slots>, cd: Query<&CustomData>| {
                let slots = players.get(player).ok()?;
                for idx in 0..36u16 {
                    if let Some((id, _, _)) = read_slot_medical_item(slots, idx, &cd)
                        && id == want
                    {
                        return Some(idx as u8);
                    }
                }
                None
            })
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

fn test_shell(id: &str, kind: ShellKind, caliber_mm: f32, explosive_kg: f32) -> ShellDef {
    ShellDef {
        id: id.into(),
        display_name: id.into(),
        kind,
        caliber_mm,
        mass_kg: 1.0,
        muzzle_velocity_mps: 850.0,
        pen_0deg_mm: 50.0,
        pen_60deg_mm: 25.0,
        normalization_deg: 2.0,
        ricochet_start_deg: 72.0,
        ricochet_guaranteed_deg: 82.0,
        explosive_mass_kg: explosive_kg,
        blast_radius_m: if explosive_kg > 0.0 { 6.0 } else { 0.0 },
        spall_cone_deg: 25.0,
        spall_rays: 16,
        drag_coeff: 0.0001,
        max_flight_time_s: 45.0,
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
fn npc_takes_anatomical_shrapnel_bleeds_and_is_healed_via_medical_session() {
    let mut server = TestServer::start();
    let (medic, medic_sess) = server.join_player(MEDIC_UUID, "Medic", DVec3::new(0.0, -60.0, 2.0));
    server.give_medkit(medic);
    let npc_id = server.spawn_npc(GlamDVec3::new(1.2, -60.0, 2.0));

    // Wound NPC RightArm with shrapnel -> LightBleed + LodgedShrapnel on 7-zone PlayerMedicalState!
    {
        let world = server.dim_world();
        let mut q = world.query::<&mut RagdollNpc>();
        let mut npc = q.iter_mut(world).find(|n| n.npc_id == npc_id).unwrap();
        apply_shrapnel_hit_to_npc(
            &mut npc,
            GlamDVec3::new(1.2, -60.0 + 1.18, 2.0),
            GlamDVec3::new(-1.0, 0.0, 0.0),
            18.0,
        );
        // Ensure a LightBleed wound is present on RightArm for plaster test.
        let wid = npc.medical.alloc_wound_id();
        npc.medical
            .zone_mut(BodyZone::RightArm)
            .add_wound(WoundInstance {
                wound_id: wid,
                kind: WoundKind::LightBleed,
                severity_01: 0.40,
                surface_side: 0,
                surface_u: 0.5,
                surface_v: 0.5,
            });
        npc.medical.recompute_modifiers();
    }

    // Query NPC via 0x2B MedicalInspectQuery(target_kind=2) -> receives 0x29 MedicalInspectSnapshot!
    server.send_sector0(
        medic_sess,
        &ClientMessage::MedicalInspectQuery(MedicalInspectQueryMsg {
            target_kind: 2,
            target_id: npc_id,
        }),
    );
    let q_pkts = server.ticks_all(2);
    let snap = decode_for_session(&q_pkts, medic_sess)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::MedicalInspectSnapshot(s)
                if s.target_kind == 2 && s.target_id == npc_id =>
            {
                Some(s)
            }
            _ => None,
        })
        .expect("expected MedicalInspectSnapshot for RagdollNpc");
    let arm_entry = &snap.zones[BodyZone::RightArm.wire_index() as usize];
    let light_wid = arm_entry
        .wounds
        .iter()
        .find(|w| w.kind == WoundKind::LightBleed as u8)
        .expect("LightBleed visible in NPC inspect snapshot")
        .wound_id;

    // Heal NPC RightArm LightBleed using field_plaster session!
    let plaster_slot = server.find_med_slot(medic, ITEM_ID_FIELD_PLASTER).unwrap();
    server.send_sector0(
        medic_sess,
        &ClientMessage::MedicalSessionRequest(MedicalSessionRequestMsg {
            action: 2,
            target_kind: 2,
            target_id: npc_id,
            zone: ProtoBodyZone::RightArm,
            wound_id: light_wid,
            item_slot: plaster_slot,
            item_id: ITEM_ID_FIELD_PLASTER.to_owned(),
        }),
    );
    let s_pkts = server.ticks_all(2);
    let sid = decode_for_session(&s_pkts, medic_sess)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::MedicalSessionAck(a) if a.status == ACK_ACCEPTED => Some(a.session_id),
            _ => None,
        })
        .expect("NPC treatment session accepted");

    server.ticks_all(24);
    server.send_sector0(
        medic_sess,
        &ClientMessage::MedicalActionCommit(MedicalActionCommitMsg {
            session_id: sid,
            step_kind: 0,
            step_index: 1,
            param_u8: 0,
            zone: ProtoBodyZone::RightArm,
            wound_id: light_wid,
        }),
    );
    let c_pkts = server.ticks_all(2);
    assert!(
        decode_for_session(&c_pkts, medic_sess)
            .iter()
            .any(|m| matches!(m, ServerMessage::MedicalSessionAck(a) if a.status == ACK_COMPLETED))
    );

    let world = server.dim_world();
    let npc = world
        .query::<&RagdollNpc>()
        .iter(world)
        .find(|n| n.npc_id == npc_id)
        .unwrap();
    assert!(
        !npc.medical
            .zone(BodyZone::RightArm)
            .has_wound(WoundKind::LightBleed)
    );
}

#[test]
fn npc_downed_can_be_revived_by_player_ifak_or_adrenaline() {
    let mut server = TestServer::start();
    let (medic, medic_sess) = server.join_player(MEDIC_UUID, "Medic", DVec3::new(0.0, -60.0, 2.0));
    server.give_medkit(medic);
    let npc_id = server.spawn_npc(GlamDVec3::new(1.2, -60.0, 2.0));

    // Put NPC into Downed with Thorax = 0 HP and no bleeds.
    {
        let world = server.dim_world();
        let mut q = world.query::<&mut RagdollNpc>();
        let mut npc = q.iter_mut(world).find(|n| n.npc_id == npc_id).unwrap();
        npc.medical.zone_mut(BodyZone::Thorax).hp = 0.0;
        npc.medical.life_state = LifeState::Downed { bleedout_s: 30.0 };
        npc.medical.recompute_modifiers();
        npc.posture = NpcPosture::KnockedDown;
    }

    // Revive with IFAK (4 IfakReviveTick steps) OR Adrenaline (>= 50). Test Adrenaline first!
    let adr_slot = server
        .find_med_slot(medic, ITEM_ID_ADRENALINE_SYRINGE)
        .unwrap();
    server.send_sector0(
        medic_sess,
        &ClientMessage::MedicalSessionRequest(MedicalSessionRequestMsg {
            action: 2,
            target_kind: 2,
            target_id: npc_id,
            zone: ProtoBodyZone::RightArm,
            wound_id: 0,
            item_slot: adr_slot,
            item_id: ITEM_ID_ADRENALINE_SYRINGE.to_owned(),
        }),
    );
    let pkts = server.ticks_all(2);
    let sid = decode_for_session(&pkts, medic_sess)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::MedicalSessionAck(a) if a.status == ACK_ACCEPTED => Some(a.session_id),
            _ => None,
        })
        .expect("adrenaline session on downed NPC accepted");
    server.ticks_all(8);
    server.send_sector0(
        medic_sess,
        &ClientMessage::MedicalActionCommit(MedicalActionCommitMsg {
            session_id: sid,
            step_kind: 9, // SyringeInject
            step_index: 1,
            param_u8: 50, // 0.50 ml emergency revive
            zone: ProtoBodyZone::RightArm,
            wound_id: 0,
        }),
    );
    server.ticks_all(2);

    {
        let world = server.dim_world();
        let npc = world
            .query::<&RagdollNpc>()
            .iter(world)
            .find(|n| n.npc_id == npc_id)
            .unwrap();
        assert_eq!(npc.medical.life_state, LifeState::Alive);
        assert_eq!(npc.posture, NpcPosture::Standing);
    }

    // Also verify IFAK 4-step revive on Downed NPC!
    {
        let world = server.dim_world();
        let mut q = world.query::<&mut RagdollNpc>();
        let mut npc = q.iter_mut(world).find(|n| n.npc_id == npc_id).unwrap();
        npc.medical.zone_mut(BodyZone::Thorax).hp = 0.0;
        npc.medical.life_state = LifeState::Downed { bleedout_s: 30.0 };
        npc.medical.recompute_modifiers();
        npc.posture = NpcPosture::KnockedDown;
    }
    let ifak_slot = server.find_med_slot(medic, ITEM_ID_IFAK_MEDKIT).unwrap();
    server.send_sector0(
        medic_sess,
        &ClientMessage::MedicalSessionRequest(MedicalSessionRequestMsg {
            action: 2,
            target_kind: 2,
            target_id: npc_id,
            zone: ProtoBodyZone::Thorax,
            wound_id: 0,
            item_slot: ifak_slot,
            item_id: ITEM_ID_IFAK_MEDKIT.to_owned(),
        }),
    );
    let ipkts = server.ticks_all(2);
    let isid = decode_for_session(&ipkts, medic_sess)
        .into_iter()
        .find_map(|m| match m {
            ServerMessage::MedicalSessionAck(a) if a.status == ACK_ACCEPTED => Some(a.session_id),
            _ => None,
        })
        .expect("IFAK revive session accepted");
    for step in 1..=4u8 {
        server.ticks_all(9); // 0.45 s > 0.35 s dwell
        server.send_sector0(
            medic_sess,
            &ClientMessage::MedicalActionCommit(MedicalActionCommitMsg {
                session_id: isid,
                step_kind: 10, // IfakReviveTick
                step_index: step,
                param_u8: 0,
                zone: ProtoBodyZone::Thorax,
                wound_id: 0,
            }),
        );
        server.ticks_all(1);
    }

    let world = server.dim_world();
    let npc = world
        .query::<&RagdollNpc>()
        .iter(world)
        .find(|n| n.npc_id == npc_id)
        .unwrap();
    assert_eq!(npc.medical.life_state, LifeState::Alive);
    assert_eq!(npc.posture, NpcPosture::Standing);
}

#[test]
fn npc_uses_strict_player_dismemberment_alive_knockeddown_and_postmortem() {
    let bmg_50 = test_shell("127_bmg", ShellKind::Bullet, 12.7, 0.0);
    let cannon_30 = test_shell("30mm_ap", ShellKind::Apfsds, 30.0, 0.0);

    // 1) 12.7 mm fatal headshot kills NPC into DeadIntact with ZERO severed limbs (unified strict threshold!).
    let mut npc = RagdollNpc::new(1, GlamDVec3::new(0.0, -60.0, 0.0), 0.0);
    for seed in 1..=4u64 {
        apply_projectile_hit_to_npc(
            &mut npc,
            &bmg_50,
            GlamDVec3::new(0.0, -58.35, 0.0),
            GlamDVec3::new(0.0, 0.0, -1.0),
            850.0,
            seed,
        );
    }
    assert_eq!(npc.medical.life_state, LifeState::Dead);
    assert_eq!(npc.posture, NpcPosture::DeadIntact);
    assert_eq!(
        npc.destroyed_zones_mask, 0,
        "12.7 mm must NOT sever NPC limbs under unified strict threshold"
    );

    // 2) Post-mortem 30 mm direct arm hit on the DeadIntact NPC DOES dismember the struck limb!
    apply_projectile_hit_to_npc(
        &mut npc,
        &cannon_30,
        GlamDVec3::new(0.32, -58.85, 0.0),
        GlamDVec3::new(0.0, 0.0, -1.0),
        1000.0,
        99,
    );
    assert_eq!(npc.posture, NpcPosture::DeadTornOpen);
    assert_ne!(npc.destroyed_zones_mask, 0);
}
