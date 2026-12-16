pub mod camera;
pub mod catalog;
pub mod control;
pub mod reticle;

use bevy::prelude::*;
use glam::{DVec3, Vec3};
use mcrs_minecraft_block::definition::{BlockStateFlags, Blocks};
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_client_world::local_player::LocalPlayerTick;
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::BlockPos;
use sector0_protocol::ServerMessage;
use sector0_protocol::messages::ImpactKind;
use sector0_vehicle_physics::{VoxelSolidQuery, step_detached_turret};

use crate::protocol_bridge::{Sector0ClientWorldState, Sector0ServerEvent};
use crate::render::decal_pass::{DecalEntry, DecalKind, Sector0DecalStore};
use crate::vehicle::camera::register_vehicle_camera;
use crate::vehicle::catalog::{VehicleSpecCatalog, default_assets_root};
use crate::vehicle::control::{
    VehicleControlState, handle_vehicle_feedback_events, poll_vehicle_controls,
    reconcile_seat_state, suppress_on_foot_inputs_when_seated, sync_vehicle_optics_to_renderer,
    tick_vehicle_input_sender, vehicle_hull_quat,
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
    world_state: Res<Sector0ClientWorldState>,
    catalog: Res<VehicleSpecCatalog>,
    mut decals: ResMut<Sector0DecalStore>,
) {
    for ev in events.read() {
        if let ServerMessage::VehicleHitDecal(hit) = &ev.message
            && let Some(rec) = world_state.vehicles.get(&hit.vehicle_id)
        {
            let local = Vec3::from_array(hit.local_pos);
            if !local.is_finite() {
                continue;
            }
            let rot = vehicle_hull_quat(rec);
            let hull_pos = DVec3::from_array(rec.smooth_pos());
            // `VehicleHitDecalMsg::local_pos` is in `parent_bone` GeckoLib rest-pose units (16 u/m).
            let (world_pos, world_norm) = if let (Some(spec), Some(geo)) =
                (catalog.get(&rec.spec_id), catalog.geo(&rec.spec_id))
                && let Some(bone_mat) = sector0_ballistics::BoneWorldTransforms::single_bone_world_mat(
                    geo,
                    spec,
                    &hit.parent_bone,
                    hull_pos,
                    rot,
                    rec.smooth_turret_yaw_rad(),
                    rec.smooth_turret_pitch_rad(),
                    rec.smooth_rcws_yaw_rad(),
                    rec.smooth_rcws_pitch_rad(),
                    &sector0_ballistics::armor_trace::BonePoseExtras::default(),
                )
            {
                let wp = bone_mat.transform_point3(local);
                let wn = bone_mat
                    .transform_vector3(Vec3::from_array(hit.local_normal))
                    .normalize_or_zero();
                (DVec3::new(f64::from(wp.x), f64::from(wp.y), f64::from(wp.z)), wn)
            } else {
                let u = catalog
                    .get(&rec.spec_id)
                    .map(|s| s.units_per_meter)
                    .filter(|u| u.is_finite() && *u > 0.0)
                    .unwrap_or(16.0);
                let local_m = Vec3::new(-local.x / u, local.y / u, local.z / u);
                let wp = hull_pos + (rot * local_m).as_dvec3();
                let n = Vec3::from_array(hit.local_normal);
                let wn = (rot * Vec3::new(-n.x, n.y, n.z)).normalize_or_zero();
                (wp, wn)
            };
            let radius = (hit.caliber_mm / 320.0).clamp(0.14, 0.75);
            let (kind, color) = match hit.kind {
                ImpactKind::Ricochet => (DecalKind::BulletHole, [0.35, 0.35, 0.38]),
                ImpactKind::Penetration | ImpactKind::Blowout | ImpactKind::TurretToss => {
                    (DecalKind::ScorchCrater, [0.02, 0.018, 0.016])
                }
                _ => (DecalKind::BulletHole, [0.06, 0.06, 0.065]),
            };
            decals.push(DecalEntry {
                pos_world: [world_pos.x, world_pos.y, world_pos.z],
                yaw_rad: rec.yaw_rad,
                normal: if world_norm.length_squared() > 0.25 {
                    [world_norm.x, world_norm.y, world_norm.z]
                } else {
                    [0.0, 1.0, 0.0]
                },
                half_extents: [radius, radius, radius],
                kind,
                color,
                alpha: 0.88,
                seed: (hit.caliber_mm * 0.13) % 7.0,
                support_block: None,
                support_state: None,
            });
        }
    }
}
