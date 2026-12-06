use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::entity::Entity;
use bevy_ecs::message::{Message, MessageReader, MessageWriter};
use bevy_ecs::prelude::{IntoScheduleConfigs, Query, Res, ResMut, Resource, Single, With, Without};
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_engine_shared::OutboundPlayerPacket;
use mcrs_minecraft_engine_world::entity::physics::Transform;
use mcrs_minecraft_engine_world::entity::player::Player;
use mcrs_minecraft_engine_world::session::{Owner, PlayerSession};
use mcrs_minecraft_engine_world::tick::TickSet;
use mcrs_minecraft_engine_world::world::dimension::Dimension;
use mcrs_minecraft_engine_world::world::storage::view::WorldView;
use sector0_ballistics::{
    BoneWorldTransforms, ProjectileState, resolve_vehicle_hit, step_projectile, trace_armor_layers,
};
use sector0_data::ammo::{ShellDef, ShellKind};
use sector0_data::vehicle::VehicleSpec;
use sector0_medical::{BodyZone, LifeState};
use sector0_protocol::messages::{
    ImpactKind, ProjectileImpactMsg, ProjectileSpawnMsg, ServerMessage, TurretDetachMsg,
};
use sector0_vehicle_physics::spawn_detached_turret;

use crate::add_dimension_scoped_plugin;
use crate::destruct_plugin::{ExplosionRequest, TickBrokenBlocks, raycast_voxels};
use crate::medical_plugin::{PlayerMedical, PlayerMedicalDamageEvent};
use crate::net_bridge::{broadcast_sector0, send_sector0_to_player};
use crate::vehicle_plugin::{NextIds, Vehicle, VehicleCatalog, VehicleOccupant};

const FIXED_TICK_DT_S: f32 = 0.05;

#[derive(Message, Clone, Debug)]
pub struct SpawnProjectileRequest {
    pub owner_vehicle_id: u32,
    pub shooter_player: Option<PlayerSession>,
    pub shell: ShellDef,
    pub origin: glam::DVec3,
    pub dir: glam::DVec3,
    pub seed: u64,
}

#[derive(Debug, Clone)]
pub struct ActiveProjectile {
    pub id: u32,
    pub owner_vehicle_id: u32,
    pub shooter_player: Option<PlayerSession>,
    pub shell: ShellDef,
    pub state: ProjectileState,
    pub seed: u64,
    pub bounces: u8,
}

#[derive(Resource, Default)]
pub struct ActiveProjectiles(pub Vec<ActiveProjectile>);

#[derive(Clone, Default)]
pub struct Sector0BallisticsPlugin;

impl Plugin for Sector0BallisticsPlugin {
    fn build(&self, app: &mut App) {
        add_dimension_scoped_plugin(app, self.clone(), |sub_app| {
            sub_app.init_resource::<ActiveProjectiles>();
            sub_app.add_message::<SpawnProjectileRequest>();
            sub_app.add_systems(
                FixedUpdate,
                (spawn_projectiles, step_projectiles)
                    .chain()
                    .in_set(TickSet::Simulate)
                    .after(crate::vehicle_plugin::step_vehicles),
            );
        });
    }
}

fn spawn_projectiles(
    mut reader: MessageReader<SpawnProjectileRequest>,
    players: Query<&Owner, With<Player>>,
    mut next_ids: ResMut<NextIds>,
    mut active: ResMut<ActiveProjectiles>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    for req in reader.read() {
        let state = ProjectileState::from_shell(req.origin, req.dir, &req.shell);
        if !state.alive {
            continue;
        }
        let id = next_ids.alloc_projectile();
        let spawn_msg = ProjectileSpawnMsg {
            projectile_id: id,
            owner_vehicle_id: req.owner_vehicle_id,
            shell_id: req.shell.id.clone(),
            origin: state.pos.to_array(),
            velocity: state.vel.as_vec3().to_array(),
            caliber_mm: req.shell.caliber_mm,
        };
        active.0.push(ActiveProjectile {
            id,
            owner_vehicle_id: req.owner_vehicle_id,
            shooter_player: req.shooter_player,
            shell: req.shell.clone(),
            state,
            seed: req.seed,
            bounces: 0,
        });
        broadcast_sector0(
            &mut packets,
            players.iter().map(|o| o.0),
            &ServerMessage::ProjectileSpawn(spawn_msg),
        );
    }
}

fn turret_local_offset_m(spec: &VehicleSpec, geo: &sector0_data::geo::GeoModel) -> glam::Vec3 {
    let inv_u = 1.0 / spec.units_per_meter.max(1.0);
    geo.find_bone(&spec.turret.yaw_bone)
        .map(|b| glam::Vec3::new(-b.pivot[0] * inv_u, b.pivot[1] * inv_u, b.pivot[2] * inv_u))
        .unwrap_or_else(|| glam::Vec3::new(0.0, 1.5, 0.0))
}

pub(crate) fn detach_vehicle_turret(
    vehicle: &mut Vehicle,
    catalog: &VehicleCatalog,
    packets: &mut MessageWriter<OutboundPlayerPacket>,
    sessions: &[PlayerSession],
    seed: u64,
) {
    let offset = catalog
        .get(&vehicle.spec_id)
        .zip(catalog.geo(&vehicle.spec_id))
        .map_or_else(
            || glam::Vec3::new(0.0, 1.5, 0.0),
            |(spec, geo)| turret_local_offset_m(spec, geo),
        );
    let dt_state = spawn_detached_turret(
        vehicle.chassis.pos,
        vehicle.chassis.rotation(),
        vehicle.chassis.vel.as_vec3(),
        vehicle.turret.yaw_rad,
        offset,
        seed,
    );
    vehicle.detached_turret = Some(dt_state);
    broadcast_sector0(
        packets,
        sessions.iter().copied(),
        &ServerMessage::TurretDetach(TurretDetachMsg {
            vehicle_id: vehicle.id,
            pos: dt_state.pos.to_array(),
            linear_vel: dt_state.linear_vel.to_array(),
            angular_vel: dt_state.angular_vel.to_array(),
            yaw_rad: dt_state.yaw_rad,
            pitch_rad: dt_state.pitch_rad,
            roll_rad: dt_state.roll_rad,
        }),
    );
}

fn ray_segment_capsule_hit(
    origin: glam::DVec3,
    dir: glam::DVec3,
    seg_len: f64,
    foot_pos: bevy_math::DVec3,
    height: f64,
    radius: f64,
) -> Option<f64> {
    let p_min = glam::DVec3::new(foot_pos.x - radius, foot_pos.y, foot_pos.z - radius);
    let p_max = glam::DVec3::new(
        foot_pos.x + radius,
        foot_pos.y + height,
        foot_pos.z + radius,
    );
    let mut tmin = 0.0_f64;
    let mut tmax = seg_len;
    for axis in 0..3 {
        let d = dir[axis];
        let o = origin[axis];
        if d.abs() < 1e-12 {
            if o < p_min[axis] || o > p_max[axis] {
                return None;
            }
        } else {
            let inv = 1.0 / d;
            let mut t1 = (p_min[axis] - o) * inv;
            let mut t2 = (p_max[axis] - o) * inv;
            if t1 > t2 {
                std::mem::swap(&mut t1, &mut t2);
            }
            tmin = tmin.max(t1);
            tmax = tmax.min(t2);
            if tmin > tmax {
                return None;
            }
        }
    }
    Some(tmin)
}

type UnseatedPlayerQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Owner,
        &'static Transform,
        &'static PlayerMedical,
    ),
    (With<Player>, Without<VehicleOccupant>),
>;

#[allow(clippy::too_many_arguments)]
pub fn step_projectiles(
    dimension: Single<Entity, With<Dimension>>,
    catalog: Res<VehicleCatalog>,
    world: WorldView,
    blocks: Option<Res<Blocks>>,
    tick_broken: Res<TickBrokenBlocks>,
    mut next_ids: ResMut<NextIds>,
    mut active: ResMut<ActiveProjectiles>,
    mut vehicles: Query<(Entity, &mut Vehicle)>,
    unseated_players: UnseatedPlayerQuery<'_, '_>,
    seated_players: Query<(Entity, &Owner, &VehicleOccupant), With<Player>>,
    mut explosions: MessageWriter<ExplosionRequest>,
    mut med_damage: MessageWriter<PlayerMedicalDamageEvent>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    let dt = FIXED_TICK_DT_S;
    let view = world.get(*dimension);
    let sessions: Vec<PlayerSession> = unseated_players
        .iter()
        .map(|(_, o, _, _)| o.0)
        .chain(seated_players.iter().map(|(_, o, _)| o.0))
        .collect();

    for proj in &mut active.0 {
        if !proj.state.alive {
            continue;
        }
        step_projectile(&mut proj.state, dt);
        let seg = proj.state.pos - proj.state.prev_pos;
        let seg_len = seg.length();
        if seg_len <= 1e-9 || !seg_len.is_finite() {
            continue;
        }
        let seg_dir = seg / seg_len;
        let impact_speed = proj.state.vel.length() as f32;

        // 1) Earliest vehicle hit along swept segment.
        let mut best_vehicle: Option<(Entity, f64, BoneWorldTransforms)> = None;
        for (veh_entity, v) in &vehicles {
            if proj.bounces == 0 && v.id == proj.owner_vehicle_id {
                continue;
            }
            let (Some(spec), Some(geo)) = (catalog.get(&v.spec_id), catalog.geo(&v.spec_id)) else {
                continue;
            };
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
            let hits = trace_armor_layers(spec, &bones, proj.state.prev_pos, seg_dir);
            if let Some(first) = hits.first()
                && f64::from(first.t_enter) <= seg_len
            {
                let t = f64::from(first.t_enter);
                if best_vehicle.as_ref().is_none_or(|(_, bt, _)| t < *bt) {
                    best_vehicle = Some((veh_entity, t, bones));
                }
            }
        }

        // 2) Earliest voxel terrain hit up to seg_len.
        let best_voxel = match (view.as_ref(), blocks.as_deref()) {
            (Some(dim_view), Some(blocks_ref)) => raycast_voxels(
                dim_view,
                blocks_ref,
                Some(&tick_broken.0),
                proj.state.prev_pos,
                seg_dir,
                seg_len,
            ),
            _ => None,
        };

        // 3) Earliest unseated player hit.
        let mut best_player: Option<(Entity, f64)> = None;
        for (p_entity, _, tf, med) in &unseated_players {
            if med.0.life_state == LifeState::Dead {
                continue;
            }
            let h = if matches!(med.0.life_state, LifeState::Downed { .. }) {
                0.65
            } else {
                1.8
            };
            if let Some(t) = ray_segment_capsule_hit(
                proj.state.prev_pos,
                seg_dir,
                seg_len,
                tf.translation,
                h,
                0.38,
            ) && best_player.as_ref().is_none_or(|(_, pt)| t < *pt)
            {
                best_player = Some((p_entity, t));
            }
        }

        let tv = best_vehicle.as_ref().map_or(f64::INFINITY, |(_, t, _)| *t);
        let tw = best_voxel.as_ref().map_or(f64::INFINITY, |h| h.dist);
        let tp = best_player.as_ref().map_or(f64::INFINITY, |(_, t)| *t);

        if tv <= tw && tv <= tp && tv.is_finite() {
            if let Some((veh_entity, t_hit, bones)) = best_vehicle
                && let Ok((_, mut target)) = vehicles.get_mut(veh_entity)
                && let Some(spec) = catalog.get(&target.spec_id)
            {
                let entry_world = proj.state.prev_pos + seg_dir * t_hit;
                let norm = trace_armor_layers(spec, &bones, proj.state.prev_pos, seg_dir)
                    .first()
                    .map_or_else(|| (-seg_dir).as_vec3(), |h| h.normal_world);
                let seed = proj.seed ^ u64::from(target.id);

                if let Some(mut outcome) = resolve_vehicle_hit(
                    spec,
                    &mut target.damage,
                    &bones,
                    &proj.shell,
                    proj.state.prev_pos,
                    seg_dir,
                    impact_speed.max(1.0),
                    seed,
                ) {
                    outcome.xray.target_vehicle_id = target.id;
                    broadcast_sector0(
                        &mut packets,
                        sessions.iter().copied(),
                        &ServerMessage::ProjectileImpact(ProjectileImpactMsg {
                            projectile_id: proj.id,
                            pos: entry_world.to_array(),
                            normal: norm.to_array(),
                            kind: outcome.kind,
                            hit_vehicle_id: Some(target.id),
                        }),
                    );
                    if let Some(session) = proj.shooter_player {
                        send_sector0_to_player(
                            &mut packets,
                            session,
                            &ServerMessage::XRayHit(outcome.xray),
                        );
                    } else {
                        broadcast_sector0(
                            &mut packets,
                            sessions.iter().copied(),
                            &ServerMessage::XRayHit(outcome.xray),
                        );
                    }

                    if outcome.detach_turret {
                        detach_vehicle_turret(&mut target, &catalog, &mut packets, &sessions, seed);
                    }

                    if outcome.knocked_out_now || outcome.crew_blast_damage > 0.0 {
                        let (blast_dmg, is_explosive) = if outcome.crew_blast_damage > 0.0 {
                            (outcome.crew_blast_damage.max(350.0), true)
                        } else {
                            (85.0, false)
                        };
                        let impulse = (seg_dir.as_vec3() * 4.0 + glam::Vec3::Y * 3.0).to_array();
                        for (player_entity, _, occ) in &seated_players {
                            if occ.vehicle_entity == veh_entity {
                                med_damage.write(PlayerMedicalDamageEvent {
                                    player: player_entity,
                                    zone: BodyZone::Thorax,
                                    damage: blast_dmg,
                                    is_explosive,
                                    impulse,
                                });
                            }
                        }
                    }

                    if outcome.ricochet_vel.is_none()
                        && matches!(proj.shell.kind, ShellKind::He | ShellKind::Heat)
                        && proj.shell.explosive_mass_kg > 0.25
                    {
                        explosions.write(ExplosionRequest {
                            center: entry_world,
                            blast_power: (proj.shell.explosive_mass_kg * 1.4).clamp(2.5, 8.0),
                            blast_radius_m: proj.shell.blast_radius_m,
                            max_crater_depth: 3,
                            exclude_player: None,
                        });
                    }

                    if let Some(refl_vel) = outcome.ricochet_vel
                        && proj.bounces < 2
                    {
                        let new_id = next_ids.alloc_projectile();
                        proj.id = new_id;
                        proj.state.pos = entry_world + norm.as_dvec3() * 0.08;
                        proj.state.prev_pos = proj.state.pos;
                        proj.state.vel = refl_vel;
                        proj.bounces += 1;
                        broadcast_sector0(
                            &mut packets,
                            sessions.iter().copied(),
                            &ServerMessage::ProjectileSpawn(ProjectileSpawnMsg {
                                projectile_id: new_id,
                                owner_vehicle_id: proj.owner_vehicle_id,
                                shell_id: proj.shell.id.clone(),
                                origin: proj.state.pos.to_array(),
                                velocity: proj.state.vel.as_vec3().to_array(),
                                caliber_mm: proj.shell.caliber_mm,
                            }),
                        );
                    } else {
                        proj.state.alive = false;
                    }
                } else {
                    proj.state.alive = false;
                }
            }
        } else if tp <= tw && tp.is_finite() {
            if let Some((p_entity, t_hit)) = best_player {
                let hit_pos = proj.state.prev_pos + seg_dir * t_hit;
                let base_dmg = if proj.shell.caliber_mm >= 20.0 {
                    250.0
                } else if proj.shell.caliber_mm >= 12.0 {
                    65.0
                } else {
                    40.0
                };
                med_damage.write(PlayerMedicalDamageEvent {
                    player: p_entity,
                    zone: BodyZone::Thorax,
                    damage: base_dmg,
                    is_explosive: proj.shell.explosive_mass_kg > 0.1,
                    impulse: (seg_dir.as_vec3() * 3.5 + glam::Vec3::Y * 1.5).to_array(),
                });
                if proj.shell.blast_radius_m > 0.0
                    && (proj.shell.kind == ShellKind::He || proj.shell.explosive_mass_kg > 0.25)
                {
                    explosions.write(ExplosionRequest {
                        center: hit_pos,
                        blast_power: (proj.shell.explosive_mass_kg * 1.4).clamp(2.5, 8.0),
                        blast_radius_m: proj.shell.blast_radius_m,
                        max_crater_depth: 3,
                        exclude_player: Some(p_entity),
                    });
                }
                broadcast_sector0(
                    &mut packets,
                    sessions.iter().copied(),
                    &ServerMessage::ProjectileImpact(ProjectileImpactMsg {
                        projectile_id: proj.id,
                        pos: hit_pos.to_array(),
                        normal: (-seg_dir).as_vec3().to_array(),
                        kind: ImpactKind::Penetration,
                        hit_vehicle_id: None,
                    }),
                );
                proj.state.alive = false;
            }
        } else if let Some(vhit) = best_voxel {
            let kind = if proj.shell.kind == ShellKind::He || proj.shell.explosive_mass_kg > 0.25 {
                explosions.write(ExplosionRequest {
                    center: vhit.pos,
                    blast_power: (proj.shell.explosive_mass_kg * 1.4).clamp(2.5, 8.0),
                    blast_radius_m: proj.shell.blast_radius_m,
                    max_crater_depth: 3,
                    exclude_player: None,
                });
                ImpactKind::TerrainBlast
            } else {
                ImpactKind::NonPenetration
            };
            broadcast_sector0(
                &mut packets,
                sessions.iter().copied(),
                &ServerMessage::ProjectileImpact(ProjectileImpactMsg {
                    projectile_id: proj.id,
                    pos: vhit.pos.to_array(),
                    normal: vhit.normal.to_array(),
                    kind,
                    hit_vehicle_id: None,
                }),
            );
            proj.state.alive = false;
        }

        if proj.state.age_s > 6.0 {
            proj.state.alive = false;
        }
    }

    active.0.retain(|p| p.state.alive);
}
