pub mod camera;
pub mod catalog;
pub mod control;
pub mod reticle;

use bevy::prelude::*;
use mcrs_minecraft_block::definition::{BlockStateFlags, Blocks};
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_client_world::local_player::LocalPlayerTick;
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::BlockPos;
use sector0_protocol::ServerMessage;
use sector0_vehicle_physics::{VoxelSolidQuery, step_detached_turret};

use crate::protocol_bridge::{
    ClientVehicleHitDecal, Sector0ClientWorldState, Sector0ServerEvent, monotonic_now_ns,
};
use crate::vehicle::camera::register_vehicle_camera;
use crate::vehicle::catalog::{VehicleSpecCatalog, default_assets_root};
use crate::vehicle::control::{
    VehicleControlState, handle_vehicle_feedback_events, poll_vehicle_controls,
    reconcile_seat_state, suppress_on_foot_inputs_when_seated, sync_vehicle_optics_to_renderer,
    tick_vehicle_input_sender,
};

struct ClientVoxelSolid<'a> {
    columns: &'a ColumnStore,
    blocks: &'a Blocks,
}

impl VoxelSolidQuery for ClientVoxelSolid<'_> {
    fn surface_height_below(&self, x: f64, y_start: f64, z: f64, max_drop: f64) -> Option<f64> {
        let bx = x.floor() as i32;
        let bz = z.floor() as i32;
        let top_y = y_start.floor() as i32;
        let min_y = (y_start - max_drop.max(0.0)).floor() as i32;
        for by in (min_y..=top_y).rev() {
            if self.is_solid(bx, by, bz) {
                return Some(f64::from(by + 1));
            }
        }
        None
    }

    fn is_solid(&self, x: i32, y: i32, z: i32) -> bool {
        self.columns.block(BlockPos::new(x, y, z)).is_ok_and(|id| {
            let flags = self.blocks.state(id).flags;
            !flags.contains(BlockStateFlags::IS_AIR)
                && flags.contains(BlockStateFlags::IS_SOLID_RENDER)
        })
    }
}

#[derive(Default)]
pub struct Sector0VehiclePlugin {
    pub assets_root: Option<std::path::PathBuf>,
}

impl Plugin for Sector0VehiclePlugin {
    fn build(&self, app: &mut App) {
        let root = self.assets_root.clone().unwrap_or_else(default_assets_root);
        let catalog = VehicleSpecCatalog::load_from_assets(&root);

        app.insert_resource(catalog)
            .init_resource::<VehicleControlState>()
            .add_systems(
                Update,
                (
                    advance_vehicle_timers,
                    reconcile_seat_state,
                    handle_vehicle_feedback_events,
                    project_vehicle_hit_decals,
                    poll_vehicle_controls
                        .before(mcrs_minecraft_client_gui::click_state::InventoryClickSystems),
                    sync_vehicle_optics_to_renderer,
                )
                    .chain(),
            )
            .add_systems(FixedPreUpdate, suppress_on_foot_inputs_when_seated)
            .add_systems(FixedPostUpdate, suppress_on_foot_inputs_when_seated)
            .add_systems(
                FixedUpdate,
                (
                    tick_vehicle_input_sender.before(LocalPlayerTick),
                    step_client_detached_turrets,
                ),
            );

        register_vehicle_camera(app);
    }
}

fn advance_vehicle_timers(time: Res<Time>, mut world_state: ResMut<Sector0ClientWorldState>) {
    let dt = time.delta_secs().clamp(0.0, 0.25);
    for rec in world_state.vehicles.values_mut() {
        rec.advance_timers(dt);
    }
    if let Some((_, ttl)) = world_state.latest_xray_hit.as_mut() {
        *ttl -= dt;
        if *ttl <= 0.0 {
            world_state.latest_xray_hit = None;
        }
    }
}

fn step_client_detached_turrets(
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    mut world_state: ResMut<Sector0ClientWorldState>,
) {
    if world_state.detached_turrets.is_empty() {
        return;
    }
    let (Some(cols), Some(blks)) = (columns.as_deref(), blocks.as_deref()) else {
        return;
    };
    let voxels = ClientVoxelSolid {
        columns: cols,
        blocks: blks,
    };
    for td in world_state.detached_turrets.values_mut() {
        step_detached_turret(&mut td.state, &voxels, 0.05);
    }
}

fn project_vehicle_hit_decals(
    mut events: MessageReader<Sector0ServerEvent>,
    mut world_state: ResMut<Sector0ClientWorldState>,
) {
    let now_s = monotonic_now_ns() as f64 * 1e-9;
    for ev in events.read() {
        if let ServerMessage::VehicleHitDecal(hit) = &ev.message
            && let Some(rec) = world_state.vehicles.get_mut(&hit.vehicle_id)
        {
            // Store bone-attached hit decals on `ClientVehicleRecord` (transformed live by the
            // renderer) instead of baking once to static world decals that float when moving.
            let already_recorded = rec.hit_decals.last().is_some_and(|prev| {
                prev.parent_bone == hit.parent_bone
                    && prev.local_pos == hit.local_pos
                    && prev.local_normal == hit.local_normal
                    && prev.shell_style == hit.shell_style
                    && (now_s - prev.impact_time_s).abs() < 0.1
            });
            if !already_recorded {
                rec.push_hit_decal(ClientVehicleHitDecal {
                    parent_bone: hit.parent_bone.clone(),
                    local_pos: hit.local_pos,
                    local_normal: hit.local_normal,
                    shell_style: hit.shell_style,
                    impact_time_s: now_s,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol_bridge::ClientVehicleRecord;
    use sector0_protocol::messages::{ImpactKind, VehicleHitDecalMsg};

    #[test]
    fn vehicle_hit_decal_event_attaches_bone_local_decal_without_duplicating() {
        let mut app = App::new();
        let mut ws = Sector0ClientWorldState::default();
        ws.vehicles.insert(
            9,
            ClientVehicleRecord {
                vehicle_id: 9,
                spec_id: "m1a2_sepv3_abrams".to_owned(),
                ..ClientVehicleRecord::default()
            },
        );
        app.insert_resource(ws)
            .add_message::<Sector0ServerEvent>()
            .add_systems(Update, project_vehicle_hit_decals);

        let msg = VehicleHitDecalMsg {
            vehicle_id: 9,
            parent_bone: "turret".to_owned(),
            local_pos: [1.5, 2.0, -3.5],
            local_normal: [0.0, 0.0, -1.0],
            caliber_mm: 120.0,
            kind: ImpactKind::Penetration,
            local_dir: [0.0, 0.0, 1.0],
            shell_style: 2,
        };
        app.world_mut().write_message(Sector0ServerEvent {
            message: ServerMessage::VehicleHitDecal(msg.clone()),
        });
        app.update();
        {
            let ws = app.world().resource::<Sector0ClientWorldState>();
            let rec = ws.vehicles.get(&9).unwrap();
            assert_eq!(rec.hit_decals.len(), 1);
            assert_eq!(rec.hit_decals[0].parent_bone, "turret");
            assert_eq!(rec.hit_decals[0].local_pos, [1.5, 2.0, -3.5]);
            assert_eq!(rec.hit_decals[0].shell_style, 2);
        }

        // Duplicate same-frame event (e.g. already stored by protocol_bridge) must not double-push.
        app.world_mut().write_message(Sector0ServerEvent {
            message: ServerMessage::VehicleHitDecal(msg),
        });
        app.update();
        assert_eq!(
            app.world()
                .resource::<Sector0ClientWorldState>()
                .vehicles
                .get(&9)
                .unwrap()
                .hit_decals
                .len(),
            1
        );
    }
}
