//! Exercise the same native player solver as mcrs_minecraft_client_world::walk.
use super::*;
use bevy::math::DVec3;
use mcrs_minecraft_physics::{
    Aabb, BlockFlags, BlockMotion, CollisionSection, CollisionTableBuilder, CollisionWorld,
    InsideBoxes, InsideEffect, Keys, NoBodies, PathType, PlayerInput, Scratch, SectionLookup,
    SectionMasks, Side, StateSpec, Tables, View, WorldBorder, tick_player,
};
use mcrs_voxel::{BlockStateId, LocalPos, SectionPos};
use sector0_protocol::messages::RELOAD_PHASE_TACTICAL;

#[derive(Clone, Copy)]
struct Floor(BlockStateId);

impl CollisionSection for Floor {
    fn masks(&self) -> Option<&SectionMasks> {
        None
    }
    fn state(&self, pos: LocalPos) -> BlockStateId {
        if pos.y() == 0 {
            self.0
        } else {
            BlockStateId::AIR
        }
    }
}

impl CollisionWorld for Floor {
    type Section<'a> = Floor;
    fn section(&self, at: SectionPos) -> SectionLookup<Floor> {
        if at.y == 0 {
            SectionLookup::Loaded(*self)
        } else {
            SectionLookup::Outside
        }
    }
    fn border(&self) -> Option<&WorldBorder> {
        None
    }
}

fn flat_floor() -> (Floor, Tables) {
    let mut builder = CollisionTableBuilder::new();
    let air = StateSpec {
        boxes: &[],
        context: None,
        flags: BlockFlags::empty(),
        inside: InsideEffect::None,
        inside_shape: InsideBoxes::FullCube,
        motion: BlockMotion::DEFAULT,
        path: PathType::Open,
    };
    assert_eq!(builder.push(air).unwrap(), BlockStateId::AIR);
    let stone = builder
        .push(StateSpec {
            boxes: &[Aabb::new(DVec3::ZERO, DVec3::ONE)],
            flags: BlockFlags::LEGACY_SOLID | BlockFlags::SOLID_RENDER,
            path: PathType::Blocked,
            ..air
        })
        .unwrap();
    (Floor(stone), Tables::new(builder.build()))
}

fn client() -> (App, Entity) {
    let mut app = App::new();
    let mut keys = ButtonInput::default();
    keys.press(KeyCode::ControlLeft);
    keys.press(KeyCode::KeyW);
    app.insert_resource(keys)
        .insert_resource(Time::<Fixed>::from_hz(20.))
        .init_resource::<Override>()
        .init_resource::<VehicleControlState>()
        .init_resource::<Sector0ClientWorldState>()
        .init_resource::<InfantryControlState>()
        .insert_resource(ClientWeaponCatalog::load_from_assets(
            &crate::vehicle::catalog::default_assets_root(),
        ))
        .add_systems(FixedPreUpdate, prepare)
        .add_systems(FixedPostUpdate, finish);
    let mut motion = LocalMotion(Default::default());
    motion.0.pose = Pose::Standing;
    motion.0.body.position = DVec3::new(0.5, 1., 0.5);
    motion.0.body.flags.on_ground = true;
    motion.0.sprint0 = true;
    let id = app.world_mut().spawn((Player, motion)).id();
    (app, id)
}

#[test]
fn weapon_pace_native_ground_tick_with_ctrl_and_recovery() {
    let (mut app, player) = client();
    let (floor, tables) = flat_floor();
    let mut scratch = Scratch::default();
    let mut actions = vec![];
    let mut step = |weapon: &str, firing: bool, reload: bool, diagonal: bool, jump: bool| {
        let w = app.world_mut();
        let mut keys = w.resource_mut::<ButtonInput<KeyCode>>();
        if diagonal {
            keys.press(KeyCode::KeyD);
        } else {
            keys.release(KeyCode::KeyD);
        }
        let mut inf = w.resource_mut::<InfantryControlState>();
        weapon.clone_into(&mut inf.last_weapon_id);
        inf.fire_anim_s = if firing { 0.03 } else { 5. };
        inf.last_reload_state = if reload { RELOAD_PHASE_TACTICAL } else { 0 };
        let start = w.get::<LocalMotion>(player).unwrap().0;
        w.run_schedule(FixedPreUpdate);
        {
            let mut motion = w.get_mut::<LocalMotion>(player).unwrap();
            let input = PlayerInput {
                keys: Keys {
                    forward: true,
                    sprint: true,
                    right: diagonal,
                    jump,
                    ..Default::default()
                },
                ..Default::default()
            };
            let prepared = motion.0;
            tick_player(
                View::new(&floor, &NoBodies, &tables),
                Side::OwnClient,
                &prepared,
                &input,
                &mut motion.0,
                &mut actions,
                &mut scratch,
            );
            if firing {
                assert!(
                    !motion.0.sprint0,
                    "native solver re-enabled sprint while firing {weapon}"
                );
            }
        }
        w.run_schedule(FixedPostUpdate);
        let end = w.get::<LocalMotion>(player).unwrap().0;
        assert_eq!(end.item_use, start.item_use);
        assert_eq!(end.attributes, start.attributes);
        assert_eq!(end.sprint_speed, start.sprint_speed);
        let delta = end.body.position - start.body.position;
        assert_eq!(jump, delta.y > 0.3);
        delta.x.hypot(delta.z) * 20.
    };
    let mut settle = |id, fire, reload, diag| {
        let mut speed = 0.;
        for _ in 0..28 {
            speed = step(id, fire, reload, diag, false);
        }
        speed
    };
    let sprint = settle("s0_pkm", false, false, false);
    let pistol = settle("glock17", true, false, false);
    let rifle = settle("ak12_2023", true, false, false);
    let heavy = settle("s0_pkm", true, false, false);
    let diagonal = settle("s0_pkm", true, false, true);
    let reload = settle("s0_pkm", false, true, false);
    eprintln!(
        "m/s sprint={sprint:.2} pistol={pistol:.2} AK={rifle:.2} PKM={heavy:.2} diagonal={diagonal:.2} reload={reload:.2}"
    );
    assert!(sprint > 5. && sprint > pistol && pistol > rifle && rifle > heavy);
    assert!(heavy > 1. && heavy < sprint * 0.35 && reload > heavy && reload < sprint);
    assert!((diagonal - heavy).abs() < 0.02);
    let mut previous = reload;
    for _ in 0..26 {
        let speed = step("s0_pkm", false, false, false, false);
        assert!(speed >= previous - 0.001 && speed - previous < 1.);
        previous = speed;
    }
    assert!((previous - sprint).abs() < 0.02);
    step("s0_pkm", true, false, false, true);
}

#[test]
fn weapon_pace_ignores_flight_swimming_vehicle_and_vanilla_use() {
    let (mut app, id) = client();
    let w = app.world_mut();
    let mut inf = w.resource_mut::<InfantryControlState>();
    inf.last_weapon_id = "s0_pkm".into();
    inf.fire_anim_s = 0.;
    let base = w.get::<LocalMotion>(id).unwrap().0;
    for variant in 0..5 {
        let mut start = base;
        match variant {
            0 => start.flight0 = true,
            1 => start.swimming = true,
            2 => start.item_use.using = true,
            3 => start.pose = Pose::Swimming,
            _ => w.resource_mut::<VehicleControlState>().seated_vehicle_id = Some(42),
        }
        w.get_mut::<LocalMotion>(id).unwrap().0 = start;
        w.run_schedule(FixedPreUpdate);
        assert_eq!(w.get::<LocalMotion>(id).unwrap().0, start);
        w.run_schedule(FixedPostUpdate);
        assert_eq!(w.get::<LocalMotion>(id).unwrap().0, start);
    }
}
