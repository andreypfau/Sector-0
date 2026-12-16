use super::*;
use bevy_ecs::message::Messages;
use mcrs_minecraft_engine_registries::test_corpus;
use mcrs_minecraft_engine_shared::PacketPayload;
use mcrs_minecraft_engine_world::palette::{ChunkBlocks, SectionStates};
use mcrs_minecraft_engine_world::world::dimension::DimensionTypeConfig;
use mcrs_minecraft_engine_world::world::storage::section::SectionIndex;
use mcrs_minecraft_engine_world::world::sub_app::DimensionLabel;
use mcrs_minecraft_protocol::{Decode, VarInt, packets::common};
use mcrs_voxel::{LocalPos, SectionPos};
use sector0_protocol::messages::NPC_AI_FLAG_DOWNED;

fn test_app() -> App {
    let mut app = App::new();
    let (blocks, _) = test_corpus();
    let stone = blocks.default_state("minecraft:stone").unwrap();
    let slab = blocks.default_state("minecraft:stone_slab").unwrap();
    let mut states = SectionStates::homogeneous(BlockStateId::AIR);
    for x in 0..16 {
        for z in 0..16 {
            states.set(LocalPos::new(x, 1, z), stone);
            states.set(LocalPos::new(x, 3, z), stone);
        }
    }
    states.set(LocalPos::new(8, 4, 6), slab);
    states.set(LocalPos::new(8, 4, 7), stone);
    let pos = SectionPos::new(0, 0, 0);
    let mut index = SectionIndex::new();
    let section = app.world_mut().spawn_empty().id();
    index.insert(pos, section);
    index.land(pos, section, ChunkBlocks::new(states), None, false);
    let dim = app
        .world_mut()
        .spawn((Dimension, index, DimensionTypeConfig::new(0, 16)))
        .id();
    app.insert_resource(DimensionLabel(dim))
        .insert_resource(blocks.clone())
        .insert_resource(VehicleCatalog::load_default())
        .init_resource::<TickBrokenBlocks>()
        .add_message::<OutboundPlayerPacket>()
        .add_plugins(Sector0NpcPlugin);
    app
}

fn tick(app: &mut App) -> Vec<ServerMessage> {
    app.world_mut().run_schedule(FixedUpdate);
    app.world_mut()
        .resource_mut::<Messages<OutboundPlayerPacket>>()
        .drain()
        .map(|pkt| {
            let PacketPayload::OwnEntityState(bytes) = pkt.data else {
                panic!("unexpected payload")
            };
            let mut slice = bytes.as_ref();
            VarInt::decode(&mut slice).unwrap();
            let common::clientbound::Payload::Raw(raw) =
                common::clientbound::Payload::decode(&mut slice).unwrap()
            else {
                panic!("expected custom payload")
            };
            sector0_protocol::decode_server(raw.data.0.0).unwrap()
        })
        .collect()
}

#[test]
fn loss_of_balance_disables_steering_immediately_and_keeps_momentum() {
    for next in [LifeState::Downed { bleedout_s: 20.0 }, LifeState::Dead] {
        let mut npc = RagdollNpc::new(1, glam::DVec3::ZERO, 0.0);
        npc.ai.enabled = true;
        npc.ai.actively_steering = true;
        npc.ai_flags = NPC_AI_FLAG_SPRINTING;
        let incoming = glam::Vec3::new(3.0, 0.0, -4.0);
        npc.vel = incoming;
        npc.medical.life_state = next;
        assert_eq!(npc.to_entry().ai_flags, 0);
        npc.sync_posture_from_medical();
        assert!(!npc.ai.actively_steering);
        assert_eq!(npc.ai_flags & !NPC_AI_FLAG_DOWNED, 0);
        assert_eq!(
            npc.to_entry().ai_flags,
            if next == LifeState::Dead {
                0
            } else {
                NPC_AI_FLAG_DOWNED
            }
        );
        assert_eq!(npc.vel, incoming);
        assert!(lean_dir_vec(npc.lean_dir_rad).dot(incoming.normalize()) > 0.99);
        assert_eq!(npc.event_seq, 1);
        npc.sync_posture_from_medical();
        assert_eq!(npc.event_seq, 1);
    }
}

#[test]
fn repeated_fall_identifiers_survive_reimpulse_and_death() {
    let mut npc = RagdollNpc::new(1, glam::DVec3::ZERO, 0.0);
    let mut prev = None;
    for generation in 1..=5 {
        npc.medical.life_state = LifeState::Downed { bleedout_s: 20.0 };
        npc.sync_posture_from_medical();
        let initial = npc.to_entry().fall.unwrap();
        assert_eq!(initial.generation, generation);
        assert!(initial.stagger.is_some());
        assert_ne!(initial.stagger, prev);
        prev = initial.stagger;
        npc.impulse = glam::Vec3::X * 2.;
        npc.bump_event();
        assert_eq!(npc.to_entry().fall, Some(initial));
        npc.medical.life_state = LifeState::Dead;
        npc.sync_posture_from_medical();
        npc.corpse_age_s = 17.;
        npc.bump_event();
        assert_eq!(npc.corpse_age_s, 17.);
        assert_eq!(npc.to_entry().fall, Some(initial));
        npc.medical.life_state = LifeState::Alive;
        npc.posture = NpcPosture::Standing;
        npc.impulse = glam::Vec3::ZERO;
        npc.bump_event();
        assert_eq!(npc.to_entry().fall, None);
    }
}

#[test]
fn temporary_knockdown_is_not_medical_downed() {
    let mut npc = RagdollNpc::new(1, glam::DVec3::ZERO, 0.0);
    npc.posture = NpcPosture::KnockedDown;
    npc.get_up_timer_s = 3.0;
    npc.bump_event();
    assert_eq!(npc.to_entry().ai_flags, 0);
    npc.anim_progress = 0.6;
    let before = npc.to_entry().event_seq;
    npc.medical.life_state = LifeState::Downed { bleedout_s: 20.0 };
    npc.sync_posture_from_medical();
    assert_eq!(npc.to_entry().ai_flags, NPC_AI_FLAG_DOWNED);
    assert_eq!(npc.to_entry().event_seq, before.wrapping_add(1));
    npc.medical.life_state = LifeState::Downed { bleedout_s: 19.9 };
    npc.sync_posture_from_medical();
    assert_eq!(npc.to_entry().event_seq, before.wrapping_add(1));
    assert_eq!(npc.to_entry().anim_progress, 0.6);
}

#[test]
fn running_fall_stops_once_then_wakes_only_when_the_floor_changes() {
    let mut app = test_app();
    let start = glam::DVec3::new(3.5, 4.0, 4.5);
    let mut npc = RagdollNpc::new(7, start, 0.0);
    npc.ai.enabled = true;
    npc.ai.actively_steering = true;
    npc.vel = glam::Vec3::X * 5.0;
    npc.medical.life_state = LifeState::Downed { bleedout_s: 20.0 };
    let id = app.world_mut().spawn(npc).id();
    let mut last_speed = 5.0;
    for _ in 0..36 {
        tick(&mut app);
        let npc = app.world().get::<RagdollNpc>(id).unwrap();
        assert_eq!(npc.event_seq, 1);
        assert_eq!(npc.pos.z, start.z);
        assert_eq!(npc.pos.y, start.y);
        assert!((0.0..=last_speed).contains(&npc.vel.x));
        last_speed = npc.vel.x;
    }
    let npc = app.world().get::<RagdollNpc>(id).unwrap();
    let rest = npc.pos;
    assert!(
        (0.7..3.2).contains(&(rest.x - start.x)),
        "slide distance out of range: {}",
        rest.x - start.x
    );
    assert_eq!(npc.vel, glam::Vec3::ZERO);
    assert_eq!(npc.anim_progress, 1.0);
    for _ in 0..25 {
        tick(&mut app);
        assert_eq!(app.world().get::<RagdollNpc>(id).unwrap().pos, rest);
    }
    for x in 3..=6 {
        app.world_mut()
            .resource_mut::<TickBrokenBlocks>()
            .0
            .insert([x, 3, 4]);
    }
    tick(&mut app);
    assert!(app.world().get::<RagdollNpc>(id).unwrap().pos.y < rest.y);
    for _ in 0..18 {
        tick(&mut app);
    }
    let npc = app.world().get::<RagdollNpc>(id).unwrap();
    assert_eq!(npc.pos, rest.with_y(2.0));
    assert_eq!(npc.vel, glam::Vec3::ZERO);
    assert_eq!(npc.event_seq, 1);
}

#[test]
fn fallen_root_stops_flush_against_slab_and_wall_without_stepping_up() {
    let mut app = test_app();
    for z in [6.5, 7.5] {
        let mut npc = RagdollNpc::new(z as u32, glam::DVec3::new(7.4, 4.0, z), 0.0);
        npc.vel = glam::Vec3::X * 5.0;
        npc.medical.life_state = LifeState::Dead;
        npc.sync_posture_from_medical();
        let id = app.world_mut().spawn(npc).id();
        for _ in 0..20 {
            tick(&mut app);
        }
        let npc = app.world().get::<RagdollNpc>(id).unwrap();
        assert!((7.45..=7.6).contains(&npc.pos.x), "{:?}", npc.pos);
        assert_eq!(npc.pos.y, 4.0);
        assert_eq!(npc.vel, glam::Vec3::ZERO);
    }
}

#[test]
fn fast_vertical_fall_cannot_tunnel_through_a_thin_floor() {
    let mut app = test_app();
    let mut npc = RagdollNpc::new(1, glam::DVec3::new(8.5, 4.7, 6.5), 0.0);
    npc.medical.life_state = LifeState::Dead;
    npc.sync_posture_from_medical();
    npc.vel.y = -22.0;
    let id = app.world_mut().spawn(npc).id();
    tick(&mut app);
    let npc = app.world().get::<RagdollNpc>(id).unwrap();
    assert_eq!(npc.pos.y, 4.5);
    assert_eq!(npc.vel, glam::Vec3::ZERO);
}

#[test]
fn join_observes_one_current_snapshot_and_unloaded_expiry_sends_one_removal() {
    let mut app = test_app();
    let mut npc = RagdollNpc::new(8, glam::DVec3::new(3.5, 4.0, 4.5), 0.0);
    npc.medical.life_state = LifeState::Dead;
    npc.sync_posture_from_medical();
    let id = app.world_mut().spawn(npc).id();
    app.world_mut().spawn((Player, Owner(PlayerSession(1))));
    let packets = tick(&mut app);
    let expected = app.world().get::<RagdollNpc>(id).unwrap().to_entry();
    assert_eq!(
        packets,
        vec![ServerMessage::RagdollNpcBatch(RagdollNpcBatchMsg {
            npcs: vec![expected]
        })]
    );
    {
        let mut npc = app.world_mut().get_mut::<RagdollNpc>(id).unwrap();
        npc.pos.x = 35.0;
        npc.corpse_age_s = CORPSE_LIFETIME_S - 0.01;
    }
    assert_eq!(tick(&mut app), vec![ServerMessage::RagdollNpcDespawn(8)]);
    assert!(app.world().get::<RagdollNpc>(id).is_none());
    assert!(tick(&mut app).is_empty());
}

#[test]
fn death_while_down_does_not_restart_the_fall() {
    let mut npc = RagdollNpc::new(2, glam::DVec3::ZERO, 0.0);
    npc.medical.life_state = LifeState::Downed { bleedout_s: 20.0 };
    npc.sync_posture_from_medical();
    npc.anim_progress = 0.7;
    npc.medical.life_state = LifeState::Dead;
    npc.sync_posture_from_medical();
    assert_eq!(npc.posture, NpcPosture::DeadIntact);
    assert_eq!(npc.anim_progress, 0.7);
    assert_eq!(npc.event_seq, 2);
    npc.corpse_age_s = 5.0;
    npc.sync_posture_from_medical();
    assert_eq!(npc.corpse_age_s, 5.0);
    assert_eq!(npc.event_seq, 2);
}

#[test]
fn return_to_standing_clears_the_previous_fall_for_a_new_life() {
    let mut npc = RagdollNpc::new(1, glam::DVec3::ZERO, 0.0);
    npc.medical.life_state = LifeState::Dead;
    npc.sync_posture_from_medical();
    npc.corpse_age_s = 85.0;
    npc.anim_progress = 1.0;
    // The existing heal command restores health, sets Standing and publishes the change.
    npc.medical.life_state = LifeState::Alive;
    npc.posture = NpcPosture::Standing;
    npc.bump_event();
    assert_eq!(npc.to_entry().anim_progress, 0.0);
    npc.medical.life_state = LifeState::Dead;
    npc.sync_posture_from_medical();
    assert_eq!(npc.corpse_age_s, 0.0);
    assert_eq!(npc.to_entry().anim_progress, 0.0);
}

#[test]
fn settled_downed_body_can_expire_without_replaying_its_motion_over_an_unloaded_chunk() {
    let mut app = test_app();
    let start = glam::DVec3::new(30.0, 4.0, 2.5);
    let mut npc = RagdollNpc::new(10, start, 0.0);
    npc.medical.life_state = LifeState::Downed { bleedout_s: 0.01 };
    npc.sync_posture_from_medical();
    npc.anim_progress = 1.0;
    let id = app.world_mut().spawn(npc).id();
    for _ in 0..5 {
        tick(&mut app);
    }
    let npc = app.world().get::<RagdollNpc>(id).unwrap();
    assert_eq!(npc.pos, start);
    assert_eq!(npc.medical.life_state, LifeState::Dead);
    assert_eq!(npc.event_seq, 2);
    assert_eq!(npc.to_entry().ai_flags, 0);
    assert_eq!(npc.to_entry().anim_progress, 1.0);
}
