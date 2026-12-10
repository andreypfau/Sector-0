use std::f32::consts::FRAC_PI_2;
use std::ops::RangeInclusive;

use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::entity::Entity;
use bevy_ecs::message::MessageWriter;
use bevy_ecs::prelude::{
    Commands, IntoScheduleConfigs, Query, Res, ResMut, Resource, Single, With,
};
use bevy_ecs::system::SystemParam;
use glam::DVec3;
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_engine_shared::OutboundPlayerPacket;
use mcrs_minecraft_engine_world::block_update::BlockSetRequest;
use mcrs_minecraft_engine_world::entity::player::Player;
use mcrs_minecraft_engine_world::session::{Owner, PlayerSession};
use mcrs_minecraft_engine_world::tick::TickSet;
use mcrs_minecraft_engine_world::world::dimension::Dimension;
use mcrs_minecraft_engine_world::world::storage::section::SectionIndex;
use mcrs_minecraft_simulation::BlockUpdateFlags;
use mcrs_voxel::{BlockPos, SectionPos};
use sector0_radio::EwJamMode;

use crate::add_dimension_scoped_plugin;
use crate::equipment_items::ITEM_ID_SHAHED_LAUNCHER_RAIL;
use crate::ew_jammer_plugin::EwJammerRegistry;
use crate::intel_plugin::{TEAM_ENEMY, TEAM_FRIENDLY};
use crate::npc_plugin::spawn_proving_ground_npcs;
use crate::uav_plugin::{UavCatalog, UavRegistry, spawn_launcher_for_command};
use crate::vehicle_plugin::{
    NextIds, Vehicle, VehicleCatalog, VehicleIndex, spawn_vehicle_with_team,
};

pub const GROUND_SURFACE_Y: i32 = -60;
pub const PLAYER_ABRAMS_SPAWN: [f64; 3] = [0.0, -60.0, 8.0];
pub const TARGET_ABRAMS_SPAWN: [f64; 3] = [0.0, -60.0, -40.0];
pub const SHAHED_LAUNCHER_SPAWN: [f64; 3] = [-14.0, GROUND_SURFACE_Y as f64, 6.0];
pub const QA_EW_TANK_SPAWN: [f64; 3] = [-95.0, GROUND_SURFACE_Y as f64, -85.0];
pub const SUPPLY_PAD_POS: [f64; 3] = [14.0, GROUND_SURFACE_Y as f64, 8.0];

pub const FENCE_X_RANGE: RangeInclusive<i32> = -20..=-10;
pub const FENCE_Y: i32 = GROUND_SURFACE_Y;
pub const FENCE_Z: i32 = -8;

pub const BRICK_WALL_X_RANGE: RangeInclusive<i32> = 10..=20;
pub const BRICK_WALL_Y_RANGE: RangeInclusive<i32> = GROUND_SURFACE_Y..=(GROUND_SURFACE_Y + 2);
pub const BRICK_WALL_Z: i32 = -16;

#[derive(Resource, Debug, Clone)]
pub struct SupplyZones(pub Vec<DVec3>);

impl Default for SupplyZones {
    fn default() -> Self {
        Self(vec![DVec3::from_array(SUPPLY_PAD_POS)])
    }
}

#[derive(Resource, Default, Debug, Clone)]
pub struct ProvingGroundState {
    pub initialized: bool,
    pub player_vehicle_id: Option<u32>,
    pub target_vehicle_id: Option<u32>,
    pub shahed_launcher_id: Option<u32>,
    pub qa_ew_vehicle_id: Option<u32>,
    pub qa_ew_jammer_id: Option<u32>,
}

/// Gates the QA enemy EW tank fixture so dedicated baseline E2E suites start jammer-free.
#[derive(Resource, Default, Debug, Clone, Copy)]
pub struct ProvingGroundQaEw(pub bool);

#[derive(Clone, Default)]
pub struct EnableProvingGroundQaEwPlugin;

impl Plugin for EnableProvingGroundQaEwPlugin {
    fn build(&self, app: &mut App) {
        add_dimension_scoped_plugin(app, self.clone(), |sub_app| {
            sub_app.insert_resource(ProvingGroundQaEw(true));
        });
    }
}

/// Skips automatic proving-ground structure/vehicle placement when running a custom Anvil map
/// (such as `worlds/novodonbass`) so the map terrain stays completely untouched.
#[derive(Clone, Default)]
pub struct DisableProvingGroundInitPlugin;

impl Plugin for DisableProvingGroundInitPlugin {
    fn build(&self, app: &mut App) {
        add_dimension_scoped_plugin(app, self.clone(), |sub_app| {
            sub_app.insert_resource(ProvingGroundState {
                initialized: true,
                ..Default::default()
            });
        });
    }
}

#[derive(Clone, Default)]
pub struct Sector0ProvingGroundPlugin;

impl Plugin for Sector0ProvingGroundPlugin {
    fn build(&self, app: &mut App) {
        add_dimension_scoped_plugin(app, self.clone(), |sub_app| {
            sub_app.init_resource::<ProvingGroundState>();
            sub_app.init_resource::<ProvingGroundQaEw>();
            sub_app.init_resource::<SupplyZones>();
            sub_app.add_systems(
                FixedUpdate,
                (
                    initialize_proving_ground,
                    bevy_ecs::prelude::ApplyDeferred,
                    mount_proving_ground_qa_jammer,
                )
                    .chain()
                    .in_set(TickSet::Simulate)
                    .before(crate::ew_jammer_plugin::step_ew_jammers),
            );
        });
    }
}

pub fn proving_ground_structure_blocks() -> Vec<([i32; 3], &'static str)> {
    let mut ops = Vec::new();

    // West lane: staggered 7-wheel suspension bumps + 2-block climbable ramp + oak fence line
    for z in [-6, -9, -12, -15] {
        let start_x = if z % 2 == 0 { -18 } else { -15 };
        for x in start_x..=(start_x + 4) {
            ops.push(([x, GROUND_SURFACE_Y, z], "minecraft:stone"));
        }
    }
    for (dz, top_y) in [(0..=2, GROUND_SURFACE_Y), (3..=5, GROUND_SURFACE_Y + 1)] {
        for z_off in dz {
            let z = -22 - z_off;
            for x in -18..=-12 {
                for y in GROUND_SURFACE_Y..=top_y {
                    ops.push(([x, y, z], "minecraft:dirt"));
                }
            }
        }
    }
    for x in FENCE_X_RANGE {
        ops.push(([x, FENCE_Y, FENCE_Z], "minecraft:oak_fence"));
    }

    // East lane: destructible brick wall + reinforced iron bunker backstop
    for x in BRICK_WALL_X_RANGE {
        for y in BRICK_WALL_Y_RANGE {
            ops.push(([x, y, BRICK_WALL_Z], "minecraft:bricks"));
        }
        for y in GROUND_SURFACE_Y..=(GROUND_SURFACE_Y + 2) {
            ops.push(([x, y, BRICK_WALL_Z - 8], "minecraft:iron_block"));
        }
    }

    // Southeast resupply pad: flush 3x3 oak_planks deck + 2 supply barrels on north corners
    for x in 13..=15 {
        for z in 7..=9 {
            ops.push(([x, GROUND_SURFACE_Y - 1, z], "minecraft:oak_planks"));
        }
    }
    ops.push(([13, GROUND_SURFACE_Y, 7], "minecraft:barrel"));
    ops.push(([15, GROUND_SURFACE_Y, 7], "minecraft:barrel"));

    ops
}

#[derive(SystemParam)]
struct ProvingGroundQaParams<'w> {
    qa_ew: Res<'w, ProvingGroundQaEw>,
    uav_catalog: Option<Res<'w, UavCatalog>>,
    uav_registry: Option<ResMut<'w, UavRegistry>>,
}

fn mount_proving_ground_qa_jammer(
    qa_ew: Res<ProvingGroundQaEw>,
    mut state: ResMut<ProvingGroundState>,
    index: Res<VehicleIndex>,
    catalog: Res<VehicleCatalog>,
    vehicles: Query<&Vehicle>,
    mut ew_jammers: Option<ResMut<EwJammerRegistry>>,
) {
    if !qa_ew.0 || !state.initialized || state.qa_ew_jammer_id.is_some() {
        return;
    }
    let (Some(veh_id), Some(ew_reg)) = (state.qa_ew_vehicle_id, ew_jammers.as_deref_mut()) else {
        return;
    };
    let Some(&v_ent) = index.0.get(&veh_id) else {
        return;
    };
    let Ok(v) = vehicles.get(v_ent) else {
        return;
    };
    let (Some(vspec), Some(geo)) = (catalog.get(&v.spec_id), catalog.geo(&v.spec_id)) else {
        return;
    };
    state.qa_ew_jammer_id = Some(ew_reg.mount_system_vehicle_jammer(
        v_ent,
        veh_id,
        v.team_id,
        vspec,
        geo,
        v,
        EwJamMode::UavOnly,
    ));
}

#[allow(clippy::too_many_arguments)]
fn initialize_proving_ground(
    dimension: Single<Entity, With<Dimension>>,
    mut state: ResMut<ProvingGroundState>,
    sections: Query<&SectionIndex>,
    players: Query<&Owner, With<Player>>,
    blocks: Option<Res<Blocks>>,
    catalog: Res<VehicleCatalog>,
    mut next_ids: ResMut<NextIds>,
    mut index: ResMut<VehicleIndex>,
    mut qa: ProvingGroundQaParams<'_>,
    mut sets: MessageWriter<BlockSetRequest>,
    mut commands: Commands,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    if state.initialized {
        return;
    }
    let Some(blocks) = blocks.as_deref() else {
        return;
    };
    let Ok(sec_idx) = sections.get(*dimension) else {
        return;
    };

    // Wait until proving-ground spawn, lanes, and target sections (y = -60 in section_y = -4) are loaded.
    let section_y = GROUND_SURFACE_Y >> 4;
    let needed = [
        SectionPos::new(0, section_y, 0),
        SectionPos::new(0, section_y, -3),
        SectionPos::new(1, section_y, -1),
        SectionPos::new(-2, section_y, -1),
    ];
    if !needed.iter().all(|sp| sec_idx.blocks(*sp).is_some()) {
        return;
    }

    for (pos, block_name) in proving_ground_structure_blocks() {
        let Some(block_state) = blocks
            .0
            .default_state(block_name)
            .or_else(|| blocks.0.default_state("minecraft:stone"))
        else {
            continue;
        };
        sets.write(BlockSetRequest {
            dimension: *dimension,
            pos: BlockPos::new(pos[0], pos[1], pos[2]),
            new_state: block_state,
            flags: BlockUpdateFlags::CLIENTS,
            recursion_left: 0,
        });
    }

    let sessions: Vec<PlayerSession> = players.iter().map(|o| o.0).collect();
    state.player_vehicle_id = spawn_vehicle_with_team(
        &mut commands,
        &catalog,
        &mut next_ids,
        &mut index,
        &mut packets,
        &sessions,
        "m1a2_sepv3_abrams",
        DVec3::from_array(PLAYER_ABRAMS_SPAWN),
        0.0,
        TEAM_FRIENDLY,
    );
    state.target_vehicle_id = spawn_vehicle_with_team(
        &mut commands,
        &catalog,
        &mut next_ids,
        &mut index,
        &mut packets,
        &sessions,
        "m1a2_sepv3_abrams",
        DVec3::from_array(TARGET_ABRAMS_SPAWN),
        FRAC_PI_2,
        TEAM_ENEMY,
    );
    if let (Some(uav_reg), Some(uav_cat)) =
        (qa.uav_registry.as_deref_mut(), qa.uav_catalog.as_deref())
    {
        state.shahed_launcher_id = spawn_launcher_for_command(
            uav_reg,
            uav_cat,
            None,
            0,
            ITEM_ID_SHAHED_LAUNCHER_RAIL,
            DVec3::from_array(SHAHED_LAUNCHER_SPAWN),
            0.0,
            TEAM_FRIENDLY,
            true,
            &mut packets,
            &sessions,
        );
    }
    if qa.qa_ew.0 {
        state.qa_ew_vehicle_id = spawn_vehicle_with_team(
            &mut commands,
            &catalog,
            &mut next_ids,
            &mut index,
            &mut packets,
            &sessions,
            "t90m_proryv",
            DVec3::from_array(QA_EW_TANK_SPAWN),
            std::f32::consts::PI,
            TEAM_ENEMY,
        );
    }
    let _ = spawn_proving_ground_npcs(&mut commands, &mut next_ids, &mut packets, &sessions);
    state.initialized = true;
}
