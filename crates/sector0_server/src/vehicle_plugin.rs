use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::message::{MessageReader, MessageWriter};
use bevy_ecs::prelude::{
    Added, Commands, DetectChangesMut, IntoScheduleConfigs, Query, Res, ResMut, Resource, Single,
    With,
};
use bevy_math::DVec3;
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_engine_player::{PoseSystems, TeleportState, process_movement};
use mcrs_minecraft_engine_shared::OutboundPlayerPacket;
use mcrs_minecraft_engine_world::block_update::BlockSetRequest;
use mcrs_minecraft_engine_world::entity::physics::Transform;
use mcrs_minecraft_engine_world::entity::player::Player;
use mcrs_minecraft_engine_world::session::Owner;
use mcrs_minecraft_engine_world::tick::TickSet;
use mcrs_minecraft_engine_world::world::dimension::Dimension;
use mcrs_minecraft_engine_world::world::storage::view::{DimensionView, WorldView};
use mcrs_minecraft_engine_world::world::sub_app::DimensionLabel;
use mcrs_minecraft_pose::Pose;
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::BlockPos;
use sector0_ballistics::{
    BoneWorldTransforms, VehicleDamageState, step_damage_timers, trace_armor_layers, trigger_fpe,
};
use sector0_data::geo::{GeoModel, parse_geo_json};
use sector0_data::vehicle::{SeatRole, VehicleSpec, WeaponRole, parse_vehicle_spec};
use sector0_destruct::BlockStrengthClass;
use sector0_medical::{BodyZone, LifeState};
use sector0_protocol::messages::{
    FLAG_HEADLIGHTS, FLAG_STABILIZER, OpticMode, SeatActionKind, ServerMessage, SmokeCloudMsg,
    VehicleInputMsg, VehicleSpawnMsg, VehicleStateMsg,
};
use sector0_vehicle_physics::{
    BarrelHeatState, DetachedTurretState, DriveInput, MobilityModifiers, TurretState,
    VehicleChassisState, VoxelSolidQuery, add_shot_heat, step_chassis, step_detached_turret,
    step_heat, step_rcws, step_turret,
};

use crate::ballistics_plugin::SpawnProjectileRequest;
use crate::destruct_plugin::{
    SectorRestoreJournalRes, TickBrokenBlocks, apply_vehicle_ram, classify_block_strength,
    is_block_solid, raycast_voxels,
};
use crate::medical_plugin::{PlayerMedical, PlayerMedicalDamageEvent};
use crate::net_bridge::{Sector0ClientPacket, broadcast_sector0, send_sector0_to_player};
use crate::{add_dimension_scoped_plugin, broadcast_dim};

const ABRAMS_SPEC_FALLBACK: &str =
    include_str!("../../../assets/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.sector0.json");
const ABRAMS_GEO_FALLBACK: &str =
    include_str!("../../../assets/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.geo.json");
const SEAT_ENTER_RADIUS_M: f64 = 12.0;
const FIXED_TICK_DT_S: f32 = 0.05;

#[derive(Resource, Clone)]
pub struct VehicleCatalog {
    entries: HashMap<String, (VehicleSpec, GeoModel)>,
}

impl VehicleCatalog {
    pub fn load_default() -> Self {
        let mut entries = HashMap::new();
        let spec_disk =
            Path::new("assets/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.sector0.json");
        let geo_disk = Path::new("assets/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.geo.json");
        let spec_str = std::fs::read_to_string(spec_disk)
            .ok()
            .unwrap_or_else(|| ABRAMS_SPEC_FALLBACK.to_owned());
        let geo_str = std::fs::read_to_string(geo_disk)
            .ok()
            .unwrap_or_else(|| ABRAMS_GEO_FALLBACK.to_owned());
        match (parse_vehicle_spec(&spec_str), parse_geo_json(&geo_str)) {
            (Ok(spec), Ok(geo)) => {
                entries.insert(spec.id.clone(), (spec, geo));
            }
            (Err(err), _) | (_, Err(err)) => {
                bevy_log::error!(%err, "failed to load m1a2_sepv3_abrams vehicle definition");
            }
        }
        Self { entries }
    }

    pub fn get(&self, id: &str) -> Option<&VehicleSpec> {
        self.entries.get(id).map(|(s, _)| s)
    }

    pub fn geo(&self, id: &str) -> Option<&GeoModel> {
        self.entries.get(id).map(|(_, g)| g)
    }
}

#[derive(Resource)]
pub struct NextIds {
    vehicle: u32,
    projectile: u32,
    smoke: u32,
}

impl Default for NextIds {
    fn default() -> Self {
        Self {
            vehicle: 1,
            projectile: 1,
            smoke: 1,
        }
    }
}

impl NextIds {
    pub fn alloc_vehicle(&mut self) -> u32 {
        let id = self.vehicle;
        self.vehicle = self.vehicle.wrapping_add(1).max(1);
        id
    }

    pub fn alloc_projectile(&mut self) -> u32 {
        let id = self.projectile;
        self.projectile = self.projectile.wrapping_add(1).max(1);
        id
    }

    pub fn alloc_smoke(&mut self) -> u32 {
        let id = self.smoke;
        self.smoke = self.smoke.wrapping_add(1).max(1);
        id
    }
}

#[derive(Resource, Default)]
pub struct VehicleIndex(pub HashMap<u32, Entity>);

#[derive(Debug, Clone)]
pub struct SmokeCloudEntry {
    pub cloud_id: u32,
    pub vehicle_id: u32,
    pub center: glam::DVec3,
    pub velocity: glam::Vec3,
    pub radius_m: f32,
    pub remaining_s: f32,
    pub blocks_thermal: bool,
}

#[derive(Resource, Default)]
pub struct SmokeClouds(pub Vec<SmokeCloudEntry>);

#[derive(Debug, Clone)]
pub struct PlayerControlSnapshot {
    pub player: Entity,
    pub throttle: f32,
    pub steer: f32,
    pub brake: bool,
    pub aim_world: glam::DVec3,
    pub fire_primary: bool,
    pub fire_secondary: bool,
    pub selected_ammo_slot: u8,
    pub headlights_on: bool,
    pub stabilizer_on: bool,
    pub optic_mode: OpticMode,
    pub optic_zoom_index: u8,
}

impl PlayerControlSnapshot {
    fn neutral(player: Entity, aim_world: glam::DVec3) -> Self {
        Self {
            player,
            throttle: 0.0,
            steer: 0.0,
            brake: false,
            aim_world,
            fire_primary: false,
            fire_secondary: false,
            selected_ammo_slot: 0,
            headlights_on: false,
            stabilizer_on: true,
            optic_mode: OpticMode::Normal,
            optic_zoom_index: 0,
        }
    }
}

#[derive(Component, Debug, Clone)]
pub struct Vehicle {
    pub id: u32,
    pub spec_id: String,
    pub chassis: VehicleChassisState,
    pub turret: TurretState,
    pub damage: VehicleDamageState,
    pub barrel_heat: Vec<BarrelHeatState>,
    pub weapon_cooldowns_s: Vec<f32>,
    pub selected_ammo_slot: u8,
    pub headlights_on: bool,
    pub stabilizer_on: bool,
    pub optic_mode: OpticMode,
    pub optic_zoom_index: u8,
    pub smoke_charges: u8,
    pub lrf_distance_m: Option<f32>,
    pub seats: BTreeMap<String, Entity>,
    pub driver_control: Option<PlayerControlSnapshot>,
    pub gunner_control: Option<PlayerControlSnapshot>,
    pub rcws_control: Option<PlayerControlSnapshot>,
    pub detached_turret: Option<DetachedTurretState>,
    pub tick_counter: u32,
}

impl Vehicle {
    pub(crate) fn remove_occupant(&mut self, player: Entity, seat_id: &str) {
        self.seats.remove(seat_id);
        if self
            .driver_control
            .as_ref()
            .is_some_and(|c| c.player == player)
        {
            self.driver_control = None;
        }
        if self
            .gunner_control
            .as_ref()
            .is_some_and(|c| c.player == player)
        {
            self.gunner_control = None;
        }
        if self
            .rcws_control
            .as_ref()
            .is_some_and(|c| c.player == player)
        {
            self.rcws_control = None;
        }
    }

    pub fn new(id: u32, spec: &VehicleSpec, pos: glam::DVec3, yaw_rad: f32) -> Self {
        let n_weapons = spec.weapons.len();
        let smoke_charges = spec.smoke_launchers.iter().map(|s| s.charges).sum();
        Self {
            id,
            spec_id: spec.id.clone(),
            chassis: VehicleChassisState::new(spec, pos, yaw_rad),
            turret: TurretState::default(),
            damage: VehicleDamageState::new(spec),
            barrel_heat: vec![BarrelHeatState::default(); n_weapons],
            weapon_cooldowns_s: vec![0.0; n_weapons],
            selected_ammo_slot: 0,
            headlights_on: false,
            stabilizer_on: true,
            optic_mode: OpticMode::Normal,
            optic_zoom_index: 0,
            smoke_charges,
            lrf_distance_m: None,
            seats: BTreeMap::new(),
            driver_control: None,
            gunner_control: None,
            rcws_control: None,
            detached_turret: None,
            tick_counter: 0,
        }
    }

    pub fn spawn_msg(&self) -> VehicleSpawnMsg {
        VehicleSpawnMsg {
            vehicle_id: self.id,
            spec_id: self.spec_id.clone(),
            pos: self.chassis.pos.to_array(),
            yaw_rad: self.chassis.yaw_rad,
            pitch_rad: self.chassis.pitch_rad,
            roll_rad: self.chassis.roll_rad,
            turret_yaw_rad: self.turret.yaw_rad,
            turret_pitch_rad: self.turret.pitch_rad,
            rcws_yaw_rad: self.turret.rcws_yaw_rad,
            rcws_pitch_rad: self.turret.rcws_pitch_rad,
        }
    }

    pub fn state_msg(&self, spec: &VehicleSpec) -> VehicleStateMsg {
        let reload_progress = spec
            .weapons
            .iter()
            .position(|w| w.role == WeaponRole::MainCannon)
            .and_then(|idx| {
                let total = (spec.weapons.get(idx)?.reload_time_s
                    * self.damage.firepower_factors().reload_time_mult)
                    .max(0.1);
                let cd = self.weapon_cooldowns_s.get(idx).copied().unwrap_or(0.0);
                Some((1.0 - cd / total).clamp(0.0, 1.0))
            })
            .unwrap_or(1.0);

        let mut flags = self.damage.state_flags();
        if self.headlights_on {
            flags |= FLAG_HEADLIGHTS;
        }
        if self.stabilizer_on {
            flags |= FLAG_STABILIZER;
        }

        VehicleStateMsg {
            vehicle_id: self.id,
            tick: self.tick_counter,
            pos: self.chassis.pos.to_array(),
            vel: self.chassis.vel.as_vec3().to_array(),
            yaw_rad: self.chassis.yaw_rad,
            pitch_rad: self.chassis.pitch_rad,
            roll_rad: self.chassis.roll_rad,
            turret_yaw_rad: self.turret.yaw_rad,
            turret_pitch_rad: self.turret.pitch_rad,
            rcws_yaw_rad: self.turret.rcws_yaw_rad,
            rcws_pitch_rad: self.turret.rcws_pitch_rad,
            gear: self.chassis.gear,
            engine_rpm: self.chassis.rpm,
            left_wheel_offsets: self.chassis.left_wheel_offsets.clone(),
            right_wheel_offsets: self.chassis.right_wheel_offsets.clone(),
            left_track_distance: self.chassis.left_track_distance,
            right_track_distance: self.chassis.right_track_distance,
            left_slip: self.chassis.left_slip,
            right_slip: self.chassis.right_slip,
            barrel_heat: self.barrel_heat.iter().map(|b| b.heat).collect(),
            lrf_distance_m: self.lrf_distance_m,
            reload_progress,
            crew_swap_timer_s: self.damage.crew_swap_timer_s,
            flags,
            selected_ammo_slot: self.selected_ammo_slot,
            bustle_ammo_count: self.damage.bustle_ammo_count,
            hull_ammo_count: self.damage.hull_ammo_count,
            smoke_charges: self.smoke_charges,
            fpe_charges: self.damage.fpe_charges,
            crew_alive_mask: self.damage.crew_alive_mask(),
            module_health: self.damage.module_status_entries(),
        }
    }
}

#[derive(Component, Debug, Clone)]
pub struct VehicleOccupant {
    pub vehicle_entity: Entity,
    pub vehicle_id: u32,
    pub seat_id: String,
    pub role: SeatRole,
}

pub struct McrsWorldVoxelQuery<'a> {
    pub view: &'a DimensionView<'a>,
    pub blocks: &'a Blocks,
    pub tick_broken: Option<&'a HashSet<[i32; 3]>>,
}

impl VoxelSolidQuery for McrsWorldVoxelQuery<'_> {
    fn surface_height_below(&self, x: f64, y_start: f64, z: f64, max_drop: f64) -> Option<f64> {
        if !x.is_finite()
            || !y_start.is_finite()
            || !z.is_finite()
            || !max_drop.is_finite()
            || max_drop < 0.0
        {
            return None;
        }
        let bx = x.floor() as i32;
        let bz = z.floor() as i32;
        let top_y = y_start.floor() as i32;
        let min_y = (y_start - max_drop).floor() as i32;
        for by in (min_y..=top_y).rev() {
            if self.is_solid(bx, by, bz) && !self.is_solid(bx, by + 1, bz) {
                let col_top = f64::from(by) + 1.0;
                if col_top <= y_start + 1e-4 && y_start - col_top <= max_drop + 1e-4 {
                    return Some(col_top);
                }
            }
        }
        None
    }

    fn is_solid(&self, x: i32, y: i32, z: i32) -> bool {
        is_block_solid(self.view, self.blocks, self.tick_broken, x, y, z)
    }
}

type VehiclePlayerQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Transform,
        &'static mut TeleportState,
        Option<&'static VehicleOccupant>,
        Option<&'static PlayerMedical>,
    ),
    With<Player>,
>;

type SeatedPoseQuery<'w, 's> = Query<
    'w,
    's,
    (&'static PlayerMedical, &'static mut Pose),
    (With<Player>, With<VehicleOccupant>),
>;

#[allow(clippy::too_many_arguments)]
pub fn spawn_vehicle(
    commands: &mut Commands,
    catalog: &VehicleCatalog,
    next_ids: &mut NextIds,
    index: &mut VehicleIndex,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    dimension: Entity,
    spec_id: &str,
    pos: glam::DVec3,
    yaw_rad: f32,
) -> Option<u32> {
    let spec = catalog.get(spec_id)?;
    let id = next_ids.alloc_vehicle();
    let vehicle = Vehicle::new(id, spec, pos, yaw_rad);
    let spawn_msg = vehicle.spawn_msg();
    let entity = commands.spawn(vehicle).id();
    index.0.insert(id, entity);
    broadcast_sector0(packets, dimension, &ServerMessage::VehicleSpawn(spawn_msg));
    Some(id)
}

#[derive(Clone, Default)]
pub struct Sector0VehiclePlugin;

impl Plugin for Sector0VehiclePlugin {
    fn build(&self, app: &mut App) {
        add_dimension_scoped_plugin(app, self.clone(), |sub_app| {
            sub_app.insert_resource(VehicleCatalog::load_default());
            sub_app.init_resource::<NextIds>();
            sub_app.init_resource::<VehicleIndex>();
            sub_app.init_resource::<SmokeClouds>();
            sub_app.add_systems(
                FixedUpdate,
                send_existing_vehicles_to_joined_players.in_set(TickSet::Project),
            );
            sub_app.add_systems(
                FixedUpdate,
                (
                    process_vehicle_client_packets,
                    step_vehicles,
                    clamp_seated_players,
                    step_smoke_clouds,
                )
                    .chain()
                    .in_set(TickSet::Simulate)
                    .after(process_movement),
            );
            sub_app.add_systems(
                FixedUpdate,
                override_seated_player_pose
                    .after(PoseSystems::Select)
                    .before(PoseSystems::Publish),
            );
        });
    }
}

fn send_existing_vehicles_to_joined_players(
    joined: Query<&Owner, (With<Player>, Added<Player>)>,
    vehicles: Query<&Vehicle>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    for &Owner(session) in &joined {
        for v in &vehicles {
            send_sector0_to_player(
                &mut packets,
                session,
                &ServerMessage::VehicleSpawn(v.spawn_msg()),
            );
        }
    }
}

fn compute_vehicle_bones(geo: &GeoModel, spec: &VehicleSpec, v: &Vehicle) -> BoneWorldTransforms {
    let mut bones = BoneWorldTransforms::from_vehicle_pose(
        geo,
        spec,
        v.chassis.pos,
        v.chassis.rotation(),
        v.turret.yaw_rad,
        v.turret.pitch_rad,
        v.turret.rcws_yaw_rad,
        v.turret.rcws_pitch_rad,
    );
    if v.damage.turret_detached {
        bones.remove_bone_subtree(geo, &spec.turret.yaw_bone);
    }
    bones
}

fn bone_pivot_world(
    geo: &GeoModel,
    bones: &BoneWorldTransforms,
    bone_name: &str,
) -> Option<glam::DVec3> {
    let bone = geo.find_bone(bone_name)?;
    let mat = bones.get(bone_name)?;
    let pt = mat.transform_point3(glam::Vec3::from_array(bone.pivot));
    pt.is_finite()
        .then(|| glam::DVec3::new(f64::from(pt.x), f64::from(pt.y), f64::from(pt.z)))
}

fn seat_world_pos(geo: &GeoModel, spec: &VehicleSpec, v: &Vehicle, seat_id: &str) -> Option<DVec3> {
    let seat = spec.seats.iter().find(|s| s.id == seat_id)?;
    let bones = compute_vehicle_bones(geo, spec, v);
    let world_pt = bones
        .get(&seat.parent_bone)
        .map(|m| m.transform_point3(glam::Vec3::from_array(seat.seat_pos)))
        .unwrap_or_else(|| v.chassis.pos.as_vec3() + glam::Vec3::Y * 1.2);
    Some(DVec3::new(
        f64::from(world_pt.x),
        f64::from(world_pt.y),
        f64::from(world_pt.z),
    ))
}

fn default_aim_ahead(v: &Vehicle) -> glam::DVec3 {
    let fwd = v.chassis.rotation() * glam::Vec3::NEG_Z;
    v.chassis.pos + fwd.as_dvec3() * 40.0 + glam::DVec3::Y * 1.5
}

fn assign_seat_control(vehicle: &mut Vehicle, player: Entity, role: SeatRole) {
    let aim = default_aim_ahead(vehicle);
    match role {
        SeatRole::DriverMain => {
            vehicle.driver_control = Some(PlayerControlSnapshot::neutral(player, aim));
        }
        SeatRole::GunnerOverride => {
            vehicle.gunner_control = Some(PlayerControlSnapshot::neutral(player, aim));
        }
        SeatRole::RcwsMg => {
            vehicle.rcws_control = Some(PlayerControlSnapshot::neutral(player, aim));
        }
        SeatRole::CommanderSight => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn process_vehicle_client_packets(
    dimension: Single<Entity, With<Dimension>>,
    label: Option<Res<DimensionLabel>>,
    mut reader: MessageReader<Sector0ClientPacket>,
    catalog: Res<VehicleCatalog>,
    index: Res<VehicleIndex>,
    mut next_ids: ResMut<NextIds>,
    mut smoke_clouds: ResMut<SmokeClouds>,
    world: WorldView,
    blocks: Option<Res<Blocks>>,
    tick_broken: Res<TickBrokenBlocks>,
    mut vehicles: Query<&mut Vehicle>,
    mut players: VehiclePlayerQuery<'_, '_>,
    mut commands: Commands,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    let host_dim = broadcast_dim(*dimension, label.as_deref());
    for pkt in reader.read() {
        match &pkt.message {
            sector0_protocol::ClientMessage::VehicleInput(msg) => {
                apply_vehicle_input(msg, pkt.entity, &catalog, &index, &mut vehicles, &players);
            }
            sector0_protocol::ClientMessage::SeatAction(msg) => {
                handle_seat_action(
                    pkt.entity,
                    msg,
                    &catalog,
                    &index,
                    &mut vehicles,
                    &mut players,
                    &mut commands,
                );
            }
            sector0_protocol::ClientMessage::LrfPing(msg) => {
                if !msg.aim_world.iter().all(|v| v.is_finite()) {
                    continue;
                }
                let Ok((_, _, Some(occ), _)) = players.get(pkt.entity) else {
                    continue;
                };
                if occ.vehicle_id != msg.vehicle_id {
                    continue;
                }
                let (Some(blocks), Some(view)) = (blocks.as_deref(), world.get(*dimension)) else {
                    continue;
                };
                let mut hit_dist: Option<f32> = None;
                let mut origin_and_dir: Option<(glam::DVec3, glam::DVec3)> = None;
                if let Ok(v) = vehicles.get(occ.vehicle_entity)
                    && !v.damage.knocked_out
                    && let (Some(spec), Some(geo)) =
                        (catalog.get(&v.spec_id), catalog.geo(&v.spec_id))
                {
                    let bones = compute_vehicle_bones(geo, spec, v);
                    let optic = spec
                        .seats
                        .iter()
                        .find(|s| s.id == occ.seat_id)
                        .and_then(|s| s.optic_id.as_deref())
                        .and_then(|oid| spec.optics.iter().find(|o| o.id == oid));
                    if optic.is_some_and(|o| o.has_lrf) {
                        let o = optic
                            .and_then(|op| {
                                bones
                                    .get(&op.parent_bone)
                                    .map(|m| m.transform_point3(glam::Vec3::from_array(op.pos)))
                            })
                            .unwrap_or_else(|| v.chassis.pos.as_vec3() + glam::Vec3::Y * 2.0);
                        let orig = glam::DVec3::new(f64::from(o.x), f64::from(o.y), f64::from(o.z));
                        let aim = glam::DVec3::new(
                            f64::from(msg.aim_world[0]),
                            f64::from(msg.aim_world[1]),
                            f64::from(msg.aim_world[2]),
                        );
                        let delta = aim - orig;
                        if delta.length_squared() > 1e-8 {
                            origin_and_dir = Some((orig, delta.normalize()));
                        }
                    }
                }
                if let Some((orig, dir)) = origin_and_dir {
                    let mut best =
                        raycast_voxels(&view, blocks, Some(&tick_broken.0), orig, dir, 4000.0)
                            .map(|h| h.dist as f32)
                            .unwrap_or(f32::INFINITY);
                    for other in &vehicles {
                        if other.id == occ.vehicle_id {
                            continue;
                        }
                        if let (Some(spec), Some(geo)) =
                            (catalog.get(&other.spec_id), catalog.geo(&other.spec_id))
                        {
                            let bones = compute_vehicle_bones(geo, spec, other);
                            if let Some(first) = trace_armor_layers(spec, &bones, orig, dir).first()
                            {
                                best = best.min(first.t_enter);
                            }
                        }
                    }
                    for cloud in &smoke_clouds.0 {
                        let oc = cloud.center - orig;
                        let proj = oc.dot(dir);
                        if proj < 0.0 {
                            continue;
                        }
                        let closest = orig + dir * proj;
                        let dist_sq = (closest - cloud.center).length_squared();
                        let r_sq = f64::from(cloud.radius_m) * f64::from(cloud.radius_m);
                        if dist_sq <= r_sq {
                            let t_enter = (proj - (r_sq - dist_sq).sqrt()).max(0.0) as f32;
                            best = best.min(t_enter);
                        }
                    }
                    if best.is_finite() {
                        hit_dist = Some(best);
                    }
                }
                if let Ok(mut v) = vehicles.get_mut(occ.vehicle_entity) {
                    v.lrf_distance_m = hit_dist;
                }
            }
            sector0_protocol::ClientMessage::SmokeDeploy => {
                let Ok((_, _, Some(occ), _)) = players.get(pkt.entity) else {
                    continue;
                };
                if let Ok(mut v) = vehicles.get_mut(occ.vehicle_entity)
                    && !v.damage.knocked_out
                    && !v.damage.turret_detached
                    && v.smoke_charges > 0
                    && let (Some(spec), Some(geo)) =
                        (catalog.get(&v.spec_id), catalog.geo(&v.spec_id))
                {
                    v.smoke_charges -= 1;
                    let bones = compute_vehicle_bones(geo, spec, &v);
                    for launcher in &spec.smoke_launchers {
                        let mat = bones.get(&launcher.parent_bone).unwrap_or_else(|| {
                            glam::Mat4::from_translation(v.chassis.pos.as_vec3())
                        });
                        let p = mat.transform_point3(glam::Vec3::from_array(launcher.pos));
                        let d = mat
                            .transform_vector3(glam::Vec3::from_array(launcher.dir))
                            .normalize_or_zero();
                        let center = glam::DVec3::new(
                            f64::from(p.x) + f64::from(d.x) * 14.0,
                            (f64::from(p.y) + f64::from(d.y) * 4.0).min(v.chassis.pos.y + 3.5),
                            f64::from(p.z) + f64::from(d.z) * 14.0,
                        );
                        let cloud_id = next_ids.alloc_smoke();
                        let msg = SmokeCloudMsg {
                            cloud_id,
                            vehicle_id: v.id,
                            center: center.to_array(),
                            velocity: [d.x * 2.0, 0.5, d.z * 2.0],
                            radius_m: 6.5,
                            duration_s: 15.0,
                            blocks_thermal: true,
                        };
                        smoke_clouds.0.push(SmokeCloudEntry {
                            cloud_id,
                            vehicle_id: v.id,
                            center,
                            velocity: glam::Vec3::from_array(msg.velocity),
                            radius_m: msg.radius_m,
                            remaining_s: msg.duration_s,
                            blocks_thermal: true,
                        });
                        broadcast_sector0(&mut packets, host_dim, &ServerMessage::SmokeCloud(msg));
                    }
                }
            }
            sector0_protocol::ClientMessage::FireExtinguisher => {
                let Ok((_, _, Some(occ), _)) = players.get(pkt.entity) else {
                    continue;
                };
                if let Ok(mut v) = vehicles.get_mut(occ.vehicle_entity) {
                    trigger_fpe(&mut v.damage);
                }
            }
        }
    }
}

fn apply_vehicle_input(
    msg: &VehicleInputMsg,
    player: Entity,
    catalog: &VehicleCatalog,
    index: &VehicleIndex,
    vehicles: &mut Query<&mut Vehicle>,
    players: &VehiclePlayerQuery<'_, '_>,
) {
    // Review Focus #5: guard every incoming float cleanly so non-finite payloads never reach physics.
    if !msg.throttle.is_finite()
        || !msg.steer.is_finite()
        || !msg.aim_world.iter().all(|v| v.is_finite())
    {
        return;
    }
    let Ok((_, _, Some(occ), med)) = players.get(player) else {
        return;
    };
    if med.is_some_and(|m| m.0.life_state != LifeState::Alive) {
        return;
    }
    if occ.vehicle_id != msg.vehicle_id {
        return;
    }
    let Some(&veh_entity) = index.0.get(&msg.vehicle_id) else {
        return;
    };
    let Ok(mut v) = vehicles.get_mut(veh_entity) else {
        return;
    };
    if v.damage.knocked_out {
        return;
    }
    let main_ammo_len = catalog
        .get(&v.spec_id)
        .and_then(|s| s.weapons.iter().find(|w| w.role == WeaponRole::MainCannon))
        .map_or(0, |w| w.ammo_ids.len());
    let valid_ammo_slot = usize::from(msg.selected_ammo_slot) < main_ammo_len;
    let aim_world = glam::DVec3::new(
        f64::from(msg.aim_world[0]),
        f64::from(msg.aim_world[1]),
        f64::from(msg.aim_world[2]),
    );
    let snap = PlayerControlSnapshot {
        player,
        throttle: msg.throttle.clamp(-1.0, 1.0),
        steer: msg.steer.clamp(-1.0, 1.0),
        brake: msg.brake,
        aim_world,
        fire_primary: msg.fire_primary,
        fire_secondary: msg.fire_secondary,
        selected_ammo_slot: msg.selected_ammo_slot,
        headlights_on: msg.headlights_on,
        stabilizer_on: msg.stabilizer_on,
        optic_mode: msg.optic_mode,
        optic_zoom_index: msg.optic_zoom_index,
    };
    let gunner_occupied = v.gunner_control.is_some();
    match occ.role {
        SeatRole::DriverMain => {
            v.headlights_on = msg.headlights_on;
            if !gunner_occupied {
                if valid_ammo_slot {
                    v.selected_ammo_slot = msg.selected_ammo_slot;
                }
                v.stabilizer_on = msg.stabilizer_on;
                v.optic_mode = msg.optic_mode;
                v.optic_zoom_index = msg.optic_zoom_index;
            }
            v.driver_control = Some(snap);
        }
        SeatRole::GunnerOverride => {
            if valid_ammo_slot {
                v.selected_ammo_slot = msg.selected_ammo_slot;
            }
            v.stabilizer_on = msg.stabilizer_on;
            v.optic_mode = msg.optic_mode;
            v.optic_zoom_index = msg.optic_zoom_index;
            v.gunner_control = Some(snap);
        }
        SeatRole::RcwsMg => {
            v.rcws_control = Some(snap);
        }
        SeatRole::CommanderSight => {
            v.optic_mode = msg.optic_mode;
            v.optic_zoom_index = msg.optic_zoom_index;
        }
    }
}

fn handle_seat_action(
    player: Entity,
    msg: &sector0_protocol::messages::SeatActionMsg,
    catalog: &VehicleCatalog,
    index: &VehicleIndex,
    vehicles: &mut Query<&mut Vehicle>,
    players: &mut VehiclePlayerQuery<'_, '_>,
    commands: &mut Commands,
) {
    let Ok((player_tf, _, existing_occ, med)) = players.get(player) else {
        return;
    };
    let player_pos = player_tf.translation;

    if msg.kind == SeatActionKind::Exit {
        if let Some(occ) = existing_occ {
            let old_veh = occ.vehicle_entity;
            let old_seat = occ.seat_id.clone();
            let mut exit_pos = player_pos;
            if let Ok(mut v) = vehicles.get_mut(old_veh) {
                let right = v.chassis.rotation() * glam::Vec3::X;
                let hull_exit = v.chassis.pos + right.as_dvec3() * 3.0;
                exit_pos = DVec3::new(hull_exit.x, v.chassis.pos.y, hull_exit.z);
                v.remove_occupant(player, &old_seat);
            }
            if let Ok((mut tf, mut tp_state, _, _)) = players.get_mut(player) {
                tf.set_if_neq(tf.with_translation(exit_pos));
                tp_state.sync(*tf);
            }
            commands.entity(player).remove::<VehicleOccupant>();
        }
        return;
    }

    if med.is_some_and(|m| m.0.life_state != LifeState::Alive) {
        return;
    }

    let Some(&target_veh_entity) = index.0.get(&msg.vehicle_id) else {
        return;
    };

    if let Some(occ) = existing_occ {
        if occ.vehicle_entity == target_veh_entity && occ.seat_id == msg.seat_id {
            return;
        }
        if msg.kind == SeatActionKind::SwitchSeat && occ.vehicle_entity != target_veh_entity {
            return;
        }
    }

    let seat_role;
    let seat_pos_opt;
    {
        let Ok(v) = vehicles.get(target_veh_entity) else {
            return;
        };
        if v.damage.knocked_out {
            return;
        }
        if v.seats.contains_key(&msg.seat_id) {
            return;
        }
        let Some(spec) = catalog.get(&v.spec_id) else {
            return;
        };
        let Some(geo) = catalog.geo(&v.spec_id) else {
            return;
        };
        let Some(seat_def) = spec.seats.iter().find(|s| s.id == msg.seat_id) else {
            return;
        };
        let dist = player_pos.distance(DVec3::new(
            v.chassis.pos.x,
            v.chassis.pos.y,
            v.chassis.pos.z,
        ));
        if msg.kind == SeatActionKind::Enter && dist > SEAT_ENTER_RADIUS_M {
            return;
        }
        seat_role = seat_def.role;
        seat_pos_opt = seat_world_pos(geo, spec, v, &msg.seat_id);
    }

    if let Some(occ) = existing_occ {
        let old_veh = occ.vehicle_entity;
        let old_seat = occ.seat_id.clone();
        if let Ok(mut old_v) = vehicles.get_mut(old_veh) {
            old_v.remove_occupant(player, &old_seat);
        }
    }

    if let Ok(mut v) = vehicles.get_mut(target_veh_entity) {
        v.seats.insert(msg.seat_id.clone(), player);
        assign_seat_control(&mut v, player, seat_role);
    }
    if let Some(seat_pos) = seat_pos_opt
        && let Ok((mut tf, mut tp_state, _, _)) = players.get_mut(player)
    {
        tf.set_if_neq(tf.with_translation(seat_pos));
        tp_state.sync(*tf);
    }
    commands.entity(player).insert(VehicleOccupant {
        vehicle_entity: target_veh_entity,
        vehicle_id: msg.vehicle_id,
        seat_id: msg.seat_id.clone(),
        role: seat_role,
    });
}

fn collect_ram_swept_blocks(
    spec: &VehicleSpec,
    chassis: &VehicleChassisState,
    view: &DimensionView<'_>,
    blocks: &Blocks,
    tick_broken: &HashSet<[i32; 3]>,
    dt: f32,
) -> Vec<[i32; 3]> {
    let speed = chassis.vel.length() as f32;
    if speed < 0.75 || !chassis.pos.is_finite() {
        return Vec::new();
    }
    let u_per_m = spec.units_per_meter.max(1.0);
    let half = glam::Vec3::from_array(spec.mobility.hull_half_extents_u) / u_per_m;
    let rot = chassis.rotation();
    let inv_rot = rot.inverse();
    let dir = (chassis.vel.as_vec3() / speed).normalize_or_zero();
    let dir_local = inv_rot * dir;
    let lookahead = (speed * dt).clamp(0.25, 1.5);

    let x_min = -half.x + dir_local.x.min(0.0) * lookahead - 0.15;
    let x_max = half.x + dir_local.x.max(0.0) * lookahead + 0.15;
    let z_min = -half.z + dir_local.z.min(0.0) * lookahead - 0.15;
    let z_max = half.z + dir_local.z.max(0.0) * lookahead + 0.15;

    let max_reach = f64::from(half.x.hypot(half.z)) + f64::from(lookahead) + 0.5;
    let min_bx = (chassis.pos.x - max_reach).floor() as i32;
    let max_bx = (chassis.pos.x + max_reach).floor() as i32;
    let min_bz = (chassis.pos.z - max_reach).floor() as i32;
    let max_bz = (chassis.pos.z + max_reach).floor() as i32;

    let mut candidates: Vec<(f32, i32, [i32; 3])> = Vec::new();
    for x in min_bx..=max_bx {
        for z in min_bz..=max_bz {
            let rel_horiz = glam::Vec3::new(
                x as f32 + 0.5 - chassis.pos.x as f32,
                0.0,
                z as f32 + 0.5 - chassis.pos.z as f32,
            );
            let local = inv_rot * rel_horiz;
            if local.x < x_min || local.x > x_max || local.z < z_min || local.z > z_max {
                continue;
            }
            let clamped_local = glam::Vec3::new(
                local.x.clamp(-half.x, half.x),
                0.0,
                local.z.clamp(-half.z, half.z),
            );
            let tread_y = chassis.pos.y + f64::from((rot * clamped_local).y);
            let min_by = (tread_y + 0.28).floor() as i32;
            let max_by = (tread_y + 1.85).floor() as i32;
            let progress = rel_horiz.dot(dir);

            for by in min_by..=max_by {
                // Skip ground blocks strictly below the tank's track contact plane.
                if f64::from(by) + 1.0 <= tread_y + 0.28 {
                    continue;
                }
                if !is_block_solid(view, blocks, Some(tick_broken), x, by, z) {
                    continue;
                }
                let Ok(state_id) = view.block(BlockPos::new(x, by, z)) else {
                    continue;
                };
                let strength = classify_block_strength(blocks, state_id);
                if strength == BlockStrengthClass::Air {
                    continue;
                }
                let always_rammable = matches!(
                    strength,
                    BlockStrengthClass::Fragile | BlockStrengthClass::WoodFence
                );
                // 1-block climbable terrain bumps/ramps with air above are handled by the 7-wheel suspension.
                if !always_rammable
                    && !is_block_solid(view, blocks, Some(tick_broken), x, by + 1, z)
                    && f64::from(by) + 1.0 <= tread_y + 1.35
                {
                    continue;
                }
                candidates.push((progress, by, [x, by, z]));
            }
        }
    }
    candidates.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    candidates.into_iter().map(|(_, _, pos)| pos).collect()
}

#[allow(clippy::too_many_arguments)]
pub fn step_vehicles(
    dimension: Single<Entity, With<Dimension>>,
    label: Option<Res<DimensionLabel>>,
    catalog: Res<VehicleCatalog>,
    world: WorldView,
    blocks: Option<Res<Blocks>>,
    mut journal: ResMut<SectorRestoreJournalRes>,
    mut tick_broken: ResMut<TickBrokenBlocks>,
    mut sets: MessageWriter<BlockSetRequest>,
    mut projectiles: MessageWriter<SpawnProjectileRequest>,
    mut med_damage: MessageWriter<PlayerMedicalDamageEvent>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
    owners: Query<&Owner>,
    occupants: Query<(Entity, &VehicleOccupant)>,
    mut vehicles: Query<(Entity, &mut Vehicle)>,
) {
    let dt = FIXED_TICK_DT_S;
    let host_dim = broadcast_dim(*dimension, label.as_deref());
    let (Some(blocks), Some(view)) = (blocks.as_deref(), world.get(*dimension)) else {
        return;
    };

    for (veh_entity, mut v) in &mut vehicles {
        v.seats.retain(|_, pe| occupants.contains(*pe));
        if v.driver_control
            .as_ref()
            .is_some_and(|c| !occupants.contains(c.player))
        {
            v.driver_control = None;
        }
        if v.gunner_control
            .as_ref()
            .is_some_and(|c| !occupants.contains(c.player))
        {
            v.gunner_control = None;
        }
        if v.rcws_control
            .as_ref()
            .is_some_and(|c| !occupants.contains(c.player))
        {
            v.rcws_control = None;
        }
        let Some(spec) = catalog.get(&v.spec_id) else {
            continue;
        };
        let Some(geo) = catalog.geo(&v.spec_id) else {
            continue;
        };

        v.tick_counter = v.tick_counter.wrapping_add(1);
        let speed = v.chassis.vel.length() as f32;
        if !v.damage.knocked_out && speed > 0.75 {
            let swept =
                collect_ram_swept_blocks(spec, &v.chassis, &view, blocks, &tick_broken.0, dt);
            let loss = apply_vehicle_ram(
                *dimension,
                &view,
                blocks,
                &mut journal.0,
                &mut tick_broken,
                &mut sets,
                spec.mobility.mass_tons,
                speed,
                &swept,
            );
            if loss > 0.0 {
                let keep = ((speed - loss).max(0.0) / speed) as f64;
                v.chassis.vel *= keep;
            }
        }

        let mob_factors = v.damage.mobility_factors();
        let left_track_intact = !v
            .damage
            .find_module("left_track")
            .is_some_and(|m| m.destroyed || m.hp <= 0.0);
        let right_track_intact = !v
            .damage
            .find_module("right_track")
            .is_some_and(|m| m.destroyed || m.hp <= 0.0);

        let mobility = MobilityModifiers {
            engine_power_mult: mob_factors.engine_power_mult,
            max_speed_mult: mob_factors.max_speed_mult,
            left_track_intact,
            right_track_intact,
        };

        let driver_snap = if !v.damage.knocked_out {
            v.driver_control.clone()
        } else {
            None
        };
        let gunner_snap = if !v.damage.knocked_out {
            v.gunner_control.clone().or_else(|| driver_snap.clone())
        } else {
            None
        };
        let drive_input = if mob_factors.can_drive {
            driver_snap.as_ref().map_or(
                DriveInput {
                    throttle: 0.0,
                    steer: 0.0,
                    brake: true,
                },
                |s| DriveInput {
                    throttle: s.throttle,
                    steer: s.steer,
                    brake: s.brake,
                },
            )
        } else {
            DriveInput {
                throttle: 0.0,
                steer: 0.0,
                brake: true,
            }
        };

        {
            let query = McrsWorldVoxelQuery {
                view: &view,
                blocks,
                tick_broken: Some(&tick_broken.0),
            };
            step_chassis(&mut v.chassis, &drive_input, spec, &query, dt, 4, mobility);
        }

        let firepower = v.damage.firepower_factors();
        let turret_aim = gunner_snap
            .as_ref()
            .map_or_else(|| default_aim_ahead(&v), |s| s.aim_world);
        let rcws_occupied = v.seats.iter().any(|(sid, _)| {
            spec.seats
                .iter()
                .any(|s| s.id == *sid && s.role == SeatRole::RcwsMg)
        });
        let rcws_snap = if !v.damage.knocked_out && rcws_occupied {
            v.rcws_control.clone()
        } else {
            None
        };
        let rcws_aim = rcws_snap.as_ref().map_or(turret_aim, |s| s.aim_world);

        let chassis_rot = v.chassis.rotation();
        let chassis_pos = v.chassis.pos;
        let stabilizer_on = v.stabilizer_on;
        let rcws_mult = if v.damage.knocked_out || v.damage.turret_detached {
            0.0
        } else if rcws_occupied {
            1.0
        } else {
            firepower.turret_traverse_mult
        };

        let pre_bones = compute_vehicle_bones(geo, spec, &v);
        let turret_pivot =
            bone_pivot_world(geo, &pre_bones, &spec.turret.pitch_bone).unwrap_or(chassis_pos);
        step_turret(
            &mut v.turret,
            chassis_rot,
            turret_pivot,
            turret_aim,
            &spec.turret,
            dt,
            stabilizer_on,
            firepower.turret_traverse_mult,
        );
        let rcws_bones = compute_vehicle_bones(geo, spec, &v);
        let rcws_pivot = spec
            .turret
            .rcws_pitch_bone
            .as_deref()
            .or(spec.turret.rcws_yaw_bone.as_deref())
            .and_then(|name| bone_pivot_world(geo, &rcws_bones, name))
            .unwrap_or(chassis_pos);
        step_rcws(
            &mut v.turret,
            chassis_rot,
            rcws_pivot,
            rcws_aim,
            &spec.turret,
            dt,
            stabilizer_on,
            rcws_mult,
        );

        let bones = compute_vehicle_bones(geo, spec, &v);
        for (idx, w) in spec.weapons.iter().enumerate() {
            if let Some(cd) = v.weapon_cooldowns_s.get_mut(idx) {
                *cd = (*cd - dt).max(0.0);
            }
            if let Some(heat) = v.barrel_heat.get_mut(idx) {
                step_heat(heat, w.cool_rate_per_sec, dt);
            }

            let (wants_fire, can_fire, shooter_entity) = match w.role {
                WeaponRole::MainCannon => (
                    gunner_snap.as_ref().is_some_and(|s| s.fire_primary),
                    firepower.can_fire_main,
                    gunner_snap.as_ref().map(|s| s.player),
                ),
                WeaponRole::CoaxMg => (
                    gunner_snap.as_ref().is_some_and(|s| s.fire_secondary),
                    firepower.can_fire_secondary,
                    gunner_snap.as_ref().map(|s| s.player),
                ),
                WeaponRole::RcwsMg => {
                    if rcws_occupied {
                        (
                            rcws_snap.as_ref().is_some_and(|s| s.fire_primary),
                            !v.damage.knocked_out && !v.damage.turret_detached,
                            rcws_snap.as_ref().map(|s| s.player),
                        )
                    } else {
                        (
                            w.fire_with_secondary_when_unmanned
                                && gunner_snap.as_ref().is_some_and(|s| s.fire_secondary),
                            firepower.can_fire_secondary,
                            gunner_snap.as_ref().map(|s| s.player),
                        )
                    }
                }
            };
            let shooter_player = shooter_entity.and_then(|pe| owners.get(pe).ok().map(|o| o.0));

            let ready_cd = v.weapon_cooldowns_s.get(idx).copied().unwrap_or(1.0) <= 0.0;
            let ready_heat = v
                .barrel_heat
                .get(idx)
                .is_some_and(BarrelHeatState::can_fire);
            if !wants_fire || !can_fire || !ready_cd || !ready_heat {
                continue;
            }
            if w.role == WeaponRole::MainCannon && !v.damage.consume_main_ammo() {
                continue;
            }
            let shell_id = match w.role {
                WeaponRole::MainCannon => w
                    .ammo_ids
                    .get(usize::from(v.selected_ammo_slot))
                    .or_else(|| w.ammo_ids.first()),
                WeaponRole::CoaxMg | WeaponRole::RcwsMg => w.ammo_ids.first(),
            };
            let Some(shell) = shell_id.and_then(|id| spec.find_shell(id)) else {
                continue;
            };
            let Some(bmat) = bones.get(&w.parent_bone) else {
                continue;
            };
            let origin_f = bmat.transform_point3(glam::Vec3::from_array(w.muzzle_pos));
            let dir_f = bmat
                .transform_vector3(glam::Vec3::from_array(w.muzzle_dir))
                .normalize_or_zero();
            if !origin_f.is_finite() || !dir_f.is_finite() || dir_f.length_squared() < 1e-8 {
                continue;
            }

            let cooldown = match w.role {
                WeaponRole::MainCannon => {
                    (w.reload_time_s * firepower.reload_time_mult).max(60.0 / w.rpm.max(1.0))
                }
                WeaponRole::CoaxMg | WeaponRole::RcwsMg => 60.0 / w.rpm.max(1.0),
            };
            if let Some(cd) = v.weapon_cooldowns_s.get_mut(idx) {
                *cd = cooldown;
            }
            if let Some(heat) = v.barrel_heat.get_mut(idx) {
                add_shot_heat(heat, w.heat_per_shot);
            }
            projectiles.write(SpawnProjectileRequest {
                owner_vehicle_id: v.id,
                shooter_player,
                shell: shell.clone(),
                origin: glam::DVec3::new(
                    f64::from(origin_f.x),
                    f64::from(origin_f.y),
                    f64::from(origin_f.z),
                ),
                dir: glam::DVec3::new(f64::from(dir_f.x), f64::from(dir_f.y), f64::from(dir_f.z)),
                seed: u64::from(v.id)
                    .wrapping_mul(1024)
                    .wrapping_add(u64::from(v.tick_counter)),
            });
        }

        let damage_events = step_damage_timers(&mut v.damage, dt);
        if damage_events.knocked_out_now {
            for (player_entity, occ) in &occupants {
                if occ.vehicle_entity == veh_entity {
                    med_damage.write(PlayerMedicalDamageEvent {
                        player: player_entity,
                        zone: BodyZone::Thorax,
                        damage: 85.0,
                        is_explosive: false,
                        impulse: [0.0, 2.0, 0.0],
                    });
                }
            }
        }
        if let Some(mut detached) = v.detached_turret {
            let query = McrsWorldVoxelQuery {
                view: &view,
                blocks,
                tick_broken: Some(&tick_broken.0),
            };
            step_detached_turret(&mut detached, &query, dt);
            v.detached_turret = Some(detached);
        }

        let state_msg = v.state_msg(spec);
        broadcast_sector0(
            &mut packets,
            host_dim,
            &ServerMessage::VehicleState(state_msg),
        );
    }
}

fn clamp_seated_players(
    catalog: Res<VehicleCatalog>,
    vehicles: Query<&Vehicle>,
    mut seated: Query<(Entity, &VehicleOccupant, &mut Transform, &mut TeleportState), With<Player>>,
) {
    for (player_entity, occ, mut tf, mut tp_state) in &mut seated {
        let Ok(v) = vehicles.get(occ.vehicle_entity) else {
            continue;
        };
        // Skip players already removed from v.seats this tick (Exit/Downed) before Commands apply.
        if v.seats.get(&occ.seat_id).copied() != Some(player_entity) {
            continue;
        }
        let (Some(spec), Some(geo)) = (catalog.get(&v.spec_id), catalog.geo(&v.spec_id)) else {
            continue;
        };
        if let Some(seat_pos) = seat_world_pos(geo, spec, v, &occ.seat_id) {
            tf.set_if_neq(tf.with_translation(seat_pos));
            tp_state.sync(*tf);
        }
    }
}

fn override_seated_player_pose(mut seated: SeatedPoseQuery<'_, '_>) {
    for (med, mut pose) in &mut seated {
        if med.0.life_state == LifeState::Alive {
            pose.set_if_neq(Pose::Crouching);
        }
    }
}

fn step_smoke_clouds(mut clouds: ResMut<SmokeClouds>) {
    let dt = FIXED_TICK_DT_S;
    for cloud in &mut clouds.0 {
        cloud.center += cloud.velocity.as_dvec3() * f64::from(dt);
        cloud.velocity *= (1.0 - 1.2 * dt).clamp(0.0, 1.0);
        cloud.remaining_s -= dt;
    }
    clouds.0.retain(|c| c.remaining_s > 0.0);
}
