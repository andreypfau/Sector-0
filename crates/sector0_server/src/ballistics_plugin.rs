use std::collections::HashSet;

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
    BoneWorldTransforms, ProjectileState, collect_blast_deco_bits, first_vehicle_surface_hit,
    resolve_fragment_vehicle_hit, resolve_vehicle_hit, step_projectile, trace_deco_cubes,
};
use sector0_data::ammo::{GuidanceMode, ShellDef, ShellKind};
use sector0_data::vehicle::VehicleSpec;
use sector0_medical::{BodyZone, LifeState};
use sector0_protocol::messages::{
    BlockDecalBatchMsg, BlockDecalEntry, CrewVoiceKind, DecalKind, ImpactKind, ProjectileImpactMsg,
    ProjectileSpawnMsg, ServerMessage, TurretDetachMsg, VehicleCueKind, VehicleCueMsg,
    VehicleHitDecalMsg,
};
use sector0_vehicle_physics::spawn_detached_turret;

use crate::add_dimension_scoped_plugin;
use crate::destruct_plugin::{
    ExplosionRequest, ShieldedVehicleFootprint, TickBrokenBlocks, raycast_voxels,
};
use crate::medical_plugin::{PlayerMedical, PlayerMedicalDamageEvent};
use crate::net_bridge::{broadcast_sector0, send_sector0_to_player};
use crate::npc_plugin::{RagdollNpc, apply_projectile_hit_to_npc, apply_shrapnel_hit_to_npc};
use crate::vehicle_plugin::{
    NextIds, Vehicle, VehicleCatalog, VehicleOccupant, vehicle_hull_half_extents_m,
};

const FIXED_TICK_DT_S: f32 = 0.05;
const SHELL_MAX_AGE_S: f32 = 6.0;
const FRAGMENT_MAX_AGE_S: f32 = 0.60;
const MAX_ACTIVE_FRAGMENTS: usize = 96;
const VEHICLE_BROADPHASE_RADIUS_SQ: f64 = 100.0;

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
    pub is_fragment: bool,
    pub ignore_vehicle_id: Option<u32>,
    pub max_age_s: f32,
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

fn build_projectile_spawn_msg(
    projectile_id: u32,
    owner_vehicle_id: u32,
    shell: &ShellDef,
    origin: [f64; 3],
    velocity: [f32; 3],
    is_ricochet: bool,
) -> ProjectileSpawnMsg {
    let (motor_burn_s, motor_accel_mps2, guidance_mode) = if is_ricochet {
        (0.0, 0.0, 0)
    } else {
        let (burn, accel) = shell
            .rocket_motor
            .as_ref()
            .map_or((0.0, 0.0), |m| (m.burn_time_s, m.thrust_accel_mps2));
        let guidance = match shell.guidance.as_ref().map(|g| g.mode) {
            Some(GuidanceMode::GpsTerminalPn) => 1,
            Some(GuidanceMode::LaserDesignatorPn) => 2,
            Some(GuidanceMode::None) | None => 0,
        };
        (burn, accel, guidance)
    };
    ProjectileSpawnMsg {
        projectile_id,
        owner_vehicle_id,
        shell_id: shell.id.clone(),
        origin,
        velocity,
        caliber_mm: shell.caliber_mm,
        drag_coeff: shell.drag_coeff,
        motor_burn_s,
        motor_accel_mps2,
        guidance_mode,
        projectile_model_id: shell.projectile_model_id.clone().unwrap_or_default(),
        render_scale: shell.projectile_render_scale,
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
        let spawn_msg = build_projectile_spawn_msg(
            id,
            req.owner_vehicle_id,
            &req.shell,
            state.pos.to_array(),
            state.vel.as_vec3().to_array(),
            false,
        );
        active.0.push(ActiveProjectile {
            id,
            owner_vehicle_id: req.owner_vehicle_id,
            shooter_player: req.shooter_player,
            shell: req.shell.clone(),
            state,
            seed: req.seed,
            bounces: 0,
            is_fragment: false,
            ignore_vehicle_id: None,
            max_age_s: SHELL_MAX_AGE_S,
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

struct CachedVehiclePose {
    entity: Entity,
    id: u32,
    spec_id: String,
    center: glam::DVec3,
    bones: BoneWorldTransforms,
}

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn next_unit_f32(state: &mut u64) -> f32 {
    let bits = (splitmix64(state) >> 40) as u32;
    bits as f32 / ((1_u32 << 24) as f32)
}

fn normal_to_mc_face(n: glam::Vec3) -> u8 {
    let ax = n.x.abs();
    let ay = n.y.abs();
    let az = n.z.abs();
    if ay >= ax && ay >= az {
        if n.y >= 0.0 { 1 } else { 0 }
    } else if az >= ax {
        if n.z >= 0.0 { 3 } else { 2 }
    } else if n.x >= 0.0 {
        5
    } else {
        4
    }
}

fn segment_hits_vehicle_sphere(
    p0: glam::DVec3,
    seg_dir: glam::DVec3,
    seg_len: f64,
    center: glam::DVec3,
) -> Option<f64> {
    let rel = center - p0;
    let t_proj = rel.dot(seg_dir).clamp(0.0, seg_len);
    let closest = p0 + seg_dir * t_proj;
    ((closest - center).length_squared() <= VEHICLE_BROADPHASE_RADIUS_SQ).then_some(t_proj)
}

#[allow(clippy::too_many_arguments)]
fn spawn_shrapnel_fragments(
    next_ids: &mut NextIds,
    shell: &ShellDef,
    owner_vehicle_id: u32,
    impact_pos: glam::DVec3,
    impact_normal: glam::Vec3,
    ignore_vehicle_id: Option<u32>,
    seed: u64,
    existing_fragments: usize,
    out: &mut Vec<ActiveProjectile>,
) {
    let (base_count, min_spd, max_spd, drag) = match shell.kind {
        ShellKind::He
        | ShellKind::Rocket
        | ShellKind::GuidedRocket
        | ShellKind::GuidedArtillery => (14_usize, 240.0_f32, 380.0_f32, 0.008_f32),
        ShellKind::Heat => (8_usize, 200.0_f32, 320.0_f32, 0.008_f32),
        ShellKind::Apfsds | ShellKind::Aphe => (4_usize, 180.0_f32, 260.0_f32, 0.009_f32),
        ShellKind::Bullet | ShellKind::SmokeShell => return,
    };
    let budget = MAX_ACTIVE_FRAGMENTS.saturating_sub(existing_fragments + out.len());
    let count = base_count.min(budget);
    if count == 0 || !impact_pos.is_finite() {
        return;
    }

    let n = if impact_normal.is_finite() && impact_normal.length_squared() > 1e-6 {
        impact_normal.normalize()
    } else {
        glam::Vec3::Y
    };
    let up_ref = if n.y.abs() < 0.9 {
        glam::Vec3::Y
    } else {
        glam::Vec3::X
    };
    let tangent = n.cross(up_ref).normalize_or_zero();
    let bitangent = n.cross(tangent).normalize_or_zero();
    let spawn_origin = impact_pos + n.as_dvec3() * 0.14;

    let mut rng = seed ^ 0xA24B_AED4_963E_E407;
    for _ in 0..count {
        let cos_theta = 0.15 + 0.83 * next_unit_f32(&mut rng);
        let sin_theta = (1.0 - cos_theta * cos_theta).max(0.0).sqrt();
        let phi = next_unit_f32(&mut rng) * std::f32::consts::TAU;
        let frag_dir = (n * cos_theta + (tangent * phi.cos() + bitangent * phi.sin()) * sin_theta)
            .normalize_or_zero();
        if frag_dir.length_squared() < 1e-6 {
            continue;
        }
        let speed = min_spd + (max_spd - min_spd) * next_unit_f32(&mut rng);
        let state =
            ProjectileState::new(spawn_origin, frag_dir.as_dvec3() * f64::from(speed), drag);
        if !state.alive {
            continue;
        }
        let frag_id = next_ids.alloc_projectile();
        let frag_seed = splitmix64(&mut rng);
        out.push(ActiveProjectile {
            id: frag_id,
            owner_vehicle_id,
            shooter_player: None,
            shell: shell.clone(),
            state,
            seed: frag_seed,
            bounces: 0,
            is_fragment: true,
            ignore_vehicle_id,
            max_age_s: FRAGMENT_MAX_AGE_S,
        });
    }
}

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
    mut ragdoll_npcs: Query<(Entity, &mut RagdollNpc)>,
    unseated_players: UnseatedPlayerQuery<'_, '_>,
    seated_players: Query<(Entity, &Owner, &VehicleOccupant), With<Player>>,
    mut explosions: MessageWriter<ExplosionRequest>,
    mut med_damage: MessageWriter<PlayerMedicalDamageEvent>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    if active.0.is_empty() {
        return;
    }

    let dt = FIXED_TICK_DT_S;
    let view = world.get(*dimension);
    let sessions: Vec<PlayerSession> = unseated_players
        .iter()
        .map(|(_, o, _, _)| o.0)
        .chain(seated_players.iter().map(|(_, o, _)| o.0))
        .collect();

    // Pre-compute BoneWorldTransforms ONCE per vehicle per tick outside the projectile loop.
    let mut cached_vehicles: Vec<CachedVehiclePose> = vehicles
        .iter()
        .filter_map(|(veh_entity, v)| {
            let (spec, geo) = (catalog.get(&v.spec_id)?, catalog.geo(&v.spec_id)?);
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
            Some(CachedVehiclePose {
                entity: veh_entity,
                id: v.id,
                spec_id: v.spec_id.clone(),
                center: v.chassis.pos + glam::DVec3::new(0.0, 1.5, 0.0),
                bones,
            })
        })
        .collect();

    let existing_fragments = active
        .0
        .iter()
        .filter(|p| p.is_fragment && p.state.alive)
        .count();
    let mut spawned_fragments: Vec<ActiveProjectile> = Vec::new();
    let mut shrapnel_decals: Vec<BlockDecalEntry> = Vec::new();
    let mut seen_decal_faces: HashSet<([i32; 3], u8)> = HashSet::new();

    for proj in &mut active.0 {
        if !proj.state.alive {
            continue;
        }
        step_projectile(&mut proj.state, dt);
        let seg = proj.state.pos - proj.state.prev_pos;
        let seg_len = seg.length();
        if seg_len <= 1e-9 || !seg_len.is_finite() {
            if proj.state.age_s > proj.max_age_s {
                proj.state.alive = false;
            }
            continue;
        }
        let seg_dir = seg / seg_len;
        let impact_speed = proj.state.vel.length() as f32;

        // Earliest voxel terrain hit up to seg_len.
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

        // Earliest unseated player hit.
        let mut best_player: Option<(Entity, f64, glam::DVec3)> = None;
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
            ) && best_player.as_ref().is_none_or(|(_, pt, _)| t < *pt)
            {
                best_player = Some((
                    p_entity,
                    t,
                    glam::DVec3::new(tf.translation.x, tf.translation.y, tf.translation.z),
                ));
            }
        }

        // Earliest living ragdoll NPC hit (standing/leaning or downed capsule).
        let is_heavy_apfsds = !proj.is_fragment
            && proj.shell.kind == ShellKind::Apfsds
            && proj.shell.caliber_mm >= 40.0;
        let mut best_npc: Option<(Entity, f64)> = None;
        let mut apfsds_npc_hits: Vec<(Entity, f64)> = Vec::new();
        for (n_entity, npc) in &ragdoll_npcs {
            if npc.is_dead() {
                continue;
            }
            let (h, r) = npc.capsule_dimensions();
            let foot = bevy_math::DVec3::new(npc.pos.x, npc.pos.y, npc.pos.z);
            if let Some(t) =
                ray_segment_capsule_hit(proj.state.prev_pos, seg_dir, seg_len, foot, h, r)
            {
                if is_heavy_apfsds {
                    apfsds_npc_hits.push((n_entity, t));
                } else if best_npc.as_ref().is_none_or(|(_, nt)| t < *nt) {
                    best_npc = Some((n_entity, t));
                }
            }
        }

        let tw = best_voxel.as_ref().map_or(f64::INFINITY, |h| h.dist);
        let tp = best_player.as_ref().map_or(f64::INFINITY, |(_, t, _)| *t);
        let tn = best_npc.as_ref().map_or(f64::INFINITY, |(_, t)| *t);

        if proj.is_fragment {
            // Lightweight physical shrapnel fragment: never triggers explosions, X-ray popups, or recursive fragments.
            let max_veh_dist = seg_len.min(tw).min(tp).min(tn);
            let mut broadphase_hits: Vec<(f64, usize)> = Vec::new();
            for (veh_idx, veh) in cached_vehicles.iter().enumerate() {
                if proj.state.age_s <= dt * 1.5 && proj.ignore_vehicle_id == Some(veh.id) {
                    continue;
                }
                if let Some(t_proj) = segment_hits_vehicle_sphere(
                    proj.state.prev_pos,
                    seg_dir,
                    max_veh_dist,
                    veh.center,
                ) {
                    broadphase_hits.push((t_proj, veh_idx));
                }
            }
            broadphase_hits.sort_by(|a, b| a.0.total_cmp(&b.0));

            let mut hit_vehicle = false;
            for &(_, veh_idx) in &broadphase_hits {
                let veh = &cached_vehicles[veh_idx];
                if let Ok((_, mut target)) = vehicles.get_mut(veh.entity)
                    && let Some(spec) = catalog.get(&veh.spec_id)
                    && let Some(fhit) = resolve_fragment_vehicle_hit(
                        spec,
                        &mut target.damage,
                        &veh.bones,
                        proj.state.prev_pos,
                        seg_dir,
                        max_veh_dist as f32,
                        proj.seed ^ u64::from(veh.id),
                    )
                {
                    broadcast_sector0(
                        &mut packets,
                        sessions.iter().copied(),
                        &ServerMessage::ProjectileImpact(ProjectileImpactMsg {
                            projectile_id: proj.id,
                            pos: fhit.entry_world.to_array(),
                            normal: fhit.normal_world.to_array(),
                            kind: fhit.kind,
                            hit_vehicle_id: Some(veh.id),
                        }),
                    );
                    proj.state.alive = false;
                    hit_vehicle = true;
                    break;
                }
            }

            if !hit_vehicle {
                if tn <= tp && tn <= tw && tn.is_finite() {
                    if let Some((n_entity, _)) = best_npc
                        && let Ok((_, mut npc)) = ragdoll_npcs.get_mut(n_entity)
                    {
                        let mut rng = proj.seed ^ 0x9E37_79B9_7F4A_7C15;
                        let dmg = 18.0 + next_unit_f32(&mut rng) * 16.0;
                        apply_shrapnel_hit_to_npc(&mut npc, seg_dir, dmg);
                        proj.state.alive = false;
                    }
                } else if tp <= tw && tp.is_finite() {
                    if let Some((p_entity, _, _)) = best_player {
                        let mut rng = proj.seed ^ 0x9E37_79B9_7F4A_7C15;
                        let zone = match splitmix64(&mut rng) % 100 {
                            0..=29 => BodyZone::Thorax,
                            30..=44 => BodyZone::LeftArm,
                            45..=59 => BodyZone::RightArm,
                            60..=74 => BodyZone::LeftLeg,
                            75..=89 => BodyZone::RightLeg,
                            _ => BodyZone::Head,
                        };
                        let dmg = 16.0 + next_unit_f32(&mut rng) * 18.0;
                        med_damage.write(PlayerMedicalDamageEvent {
                            player: p_entity,
                            zone,
                            damage: dmg,
                            is_explosive: false,
                            impulse: (seg_dir.as_vec3() * 1.4 + glam::Vec3::Y * 0.4).to_array(),
                        });
                        proj.state.alive = false;
                    }
                } else if let Some(vhit) = best_voxel {
                    let face = normal_to_mc_face(vhit.normal);
                    if seen_decal_faces.insert((vhit.voxel, face)) {
                        shrapnel_decals.push(BlockDecalEntry {
                            pos: vhit.voxel,
                            face,
                            kind: DecalKind::ShrapnelChips,
                        });
                    }
                    proj.state.alive = false;
                }
            }

            if proj.state.age_s > proj.max_age_s {
                proj.state.alive = false;
            }
            continue;
        }

        // Primary shell: earliest vehicle hit along swept segment using cached bones + broadphase sphere.
        let mut best_vehicle: Option<(usize, f64, glam::Vec3)> = None;
        let mut best_deco_only: Option<(usize, sector0_ballistics::DecoCubeHit)> = None;
        for (veh_idx, veh) in cached_vehicles.iter().enumerate() {
            if proj.bounces == 0 && veh.id == proj.owner_vehicle_id {
                continue;
            }
            if segment_hits_vehicle_sphere(proj.state.prev_pos, seg_dir, seg_len, veh.center)
                .is_none()
            {
                continue;
            }
            let Some(spec) = catalog.get(&veh.spec_id) else {
                continue;
            };
            if let Some((t_enter, normal_world)) =
                first_vehicle_surface_hit(spec, &veh.bones, proj.state.prev_pos, seg_dir)
                && f64::from(t_enter) <= seg_len
            {
                let t = f64::from(t_enter);
                if best_vehicle.as_ref().is_none_or(|(_, bt, _)| t < *bt) {
                    best_vehicle = Some((veh_idx, t, normal_world));
                }
            }
            if let Some(deco_cubes) = catalog.deco_cubes(&veh.spec_id)
                && let Ok((_, target_ro)) = vehicles.get(veh.entity)
            {
                let deco_hits = trace_deco_cubes(
                    deco_cubes,
                    target_ro.destroyed_deco_mask,
                    &veh.bones,
                    proj.state.prev_pos,
                    seg_dir,
                    seg_len as f32,
                );
                if let Some(&first_deco) = deco_hits.first()
                    && best_deco_only
                        .as_ref()
                        .is_none_or(|(_, bh)| first_deco.t_enter < bh.t_enter)
                {
                    best_deco_only = Some((veh_idx, first_deco));
                }
            }
        }

        let tv = best_vehicle.as_ref().map_or(f64::INFINITY, |(_, t, _)| *t);

        // Break any individual exterior decorative cubes (rack bars, smoke launchers, antennas,
        // exhaust louvers) intersected along the shot ray BEFORE hitting armor/terrain/players.
        let stop_before = tv.min(tw).min(tp).min(tn).min(seg_len);
        if let Some((deco_veh_idx, first_deco)) = best_deco_only
            && f64::from(first_deco.t_enter) <= stop_before + 0.05
        {
            let deco_veh = &cached_vehicles[deco_veh_idx];
            if let Some(deco_cubes) = catalog.deco_cubes(&deco_veh.spec_id)
                && let Ok((_, mut target)) = vehicles.get_mut(deco_veh.entity)
            {
                let deco_hits = trace_deco_cubes(
                    deco_cubes,
                    target.destroyed_deco_mask,
                    &deco_veh.bones,
                    proj.state.prev_pos,
                    seg_dir,
                    (stop_before + 0.35) as f32,
                );
                if proj.shell.caliber_mm < 20.0 {
                    // MG bullets snap the first struck deco piece with metallic sparks and stop there.
                    if let Some(&hit) = deco_hits.first()
                        && f64::from(hit.t_enter) < tv
                    {
                        target.destroyed_deco_mask |= 1_u64 << hit.bit;
                        broadcast_sector0(
                            &mut packets,
                            sessions.iter().copied(),
                            &ServerMessage::ProjectileImpact(ProjectileImpactMsg {
                                projectile_id: proj.id,
                                pos: hit.entry_world.to_array(),
                                normal: hit.normal_world.to_array(),
                                kind: ImpactKind::NonPenetration,
                                hit_vehicle_id: Some(target.id),
                            }),
                        );
                        proj.state.alive = false;
                        continue;
                    }
                } else {
                    // Cannon rounds shear through every deco piece on the ray and continue unimpeded into armor/terrain.
                    for hit in deco_hits {
                        target.destroyed_deco_mask |= 1_u64 << hit.bit;
                    }
                }
            }
        }

        // Heavy APFSDS kinetic penetrators over-penetrate soft humanoid targets and continue to
        // impact armor/terrain behind them on the same tick.
        if !apfsds_npc_hits.is_empty() {
            let stop_t = tv.min(tw).min(tp);
            apfsds_npc_hits.sort_by(|a, b| a.1.total_cmp(&b.1));
            for (n_entity, t_hit) in apfsds_npc_hits {
                if t_hit > stop_t {
                    break;
                }
                if let Ok((_, mut npc)) = ragdoll_npcs.get_mut(n_entity) {
                    let hit_pos = proj.state.prev_pos + seg_dir * t_hit;
                    apply_projectile_hit_to_npc(
                        &mut npc,
                        &proj.shell,
                        hit_pos,
                        seg_dir,
                        impact_speed.max(1.0),
                        proj.seed,
                    );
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
                }
            }
        }

        if tv <= tw && tv <= tp && tv <= tn && tv.is_finite() {
            if let Some((veh_idx, t_hit, norm)) = best_vehicle {
                let veh_entity = cached_vehicles[veh_idx].entity;
                let veh_spec_id = cached_vehicles[veh_idx].spec_id.clone();
                if let Ok((_, mut target)) = vehicles.get_mut(veh_entity)
                    && let Some(spec) = catalog.get(&veh_spec_id)
                {
                    let entry_world = proj.state.prev_pos + seg_dir * t_hit;
                    let seed = proj.seed ^ u64::from(target.id);
                    let was_on_fire = target.damage.fuel_fire_active;
                    let was_already_dead = target.damage.knocked_out;

                    if let Some(mut outcome) = resolve_vehicle_hit(
                        spec,
                        &mut target.damage,
                        &cached_vehicles[veh_idx].bones,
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
                        if proj.shell.caliber_mm >= 20.0 {
                            broadcast_sector0(
                                &mut packets,
                                sessions.iter().copied(),
                                &ServerMessage::VehicleHitDecal(VehicleHitDecalMsg {
                                    vehicle_id: target.id,
                                    parent_bone: outcome.hit_plate_bone.clone(),
                                    local_pos: outcome.hit_local_pos,
                                    local_normal: outcome.hit_local_normal,
                                    caliber_mm: proj.shell.caliber_mm,
                                    kind: outcome.kind,
                                }),
                            );
                        }
                        if let Some(era_pos) = outcome.era_detonated_pos {
                            broadcast_sector0(
                                &mut packets,
                                sessions.iter().copied(),
                                &ServerMessage::VehicleCue(VehicleCueMsg {
                                    vehicle_id: target.id,
                                    kind: VehicleCueKind::EraDetonate,
                                    pos: era_pos.to_array(),
                                    intensity: 1.0,
                                }),
                            );
                        }
                        let victim_sessions: Vec<PlayerSession> = seated_players
                            .iter()
                            .filter(|(_, _, occ)| occ.vehicle_entity == veh_entity)
                            .map(|(_, o, _)| o.0)
                            .collect();
                        if outcome.track_broken_now {
                            broadcast_sector0(
                                &mut packets,
                                sessions.iter().copied(),
                                &ServerMessage::VehicleCue(VehicleCueMsg {
                                    vehicle_id: target.id,
                                    kind: VehicleCueKind::TrackSnap,
                                    pos: entry_world.to_array(),
                                    intensity: 1.0,
                                }),
                            );
                            for &vs in &victim_sessions {
                                send_sector0_to_player(
                                    &mut packets,
                                    vs,
                                    &ServerMessage::VehicleCue(VehicleCueMsg {
                                        vehicle_id: target.id,
                                        kind: VehicleCueKind::CrewVoice(CrewVoiceKind::TrackBroken),
                                        pos: target.chassis.pos.to_array(),
                                        intensity: 1.0,
                                    }),
                                );
                            }
                        }
                        if outcome.barrel_damaged_now {
                            for &vs in &victim_sessions {
                                send_sector0_to_player(
                                    &mut packets,
                                    vs,
                                    &ServerMessage::VehicleCue(VehicleCueMsg {
                                        vehicle_id: target.id,
                                        kind: VehicleCueKind::CrewVoice(
                                            CrewVoiceKind::BarrelDamaged,
                                        ),
                                        pos: target.chassis.pos.to_array(),
                                        intensity: 1.0,
                                    }),
                                );
                            }
                        }
                        if !was_on_fire && target.damage.fuel_fire_active {
                            for &vs in &victim_sessions {
                                send_sector0_to_player(
                                    &mut packets,
                                    vs,
                                    &ServerMessage::VehicleCue(VehicleCueMsg {
                                        vehicle_id: target.id,
                                        kind: VehicleCueKind::CrewVoice(CrewVoiceKind::FireAlert),
                                        pos: target.chassis.pos.to_array(),
                                        intensity: 1.0,
                                    }),
                                );
                            }
                        }
                        if matches!(
                            outcome.kind,
                            ImpactKind::NonPenetration | ImpactKind::Ricochet
                        ) && proj.shell.caliber_mm >= 40.0
                        {
                            let conc_intensity = (proj.shell.caliber_mm / 120.0).clamp(0.4, 1.0);
                            for &vs in &victim_sessions {
                                send_sector0_to_player(
                                    &mut packets,
                                    vs,
                                    &ServerMessage::VehicleCue(VehicleCueMsg {
                                        vehicle_id: target.id,
                                        kind: VehicleCueKind::ConcussionNonPen,
                                        pos: entry_world.to_array(),
                                        intensity: conc_intensity,
                                    }),
                                );
                            }
                        }
                        if !was_already_dead {
                            if let Some(session) = proj.shooter_player {
                                send_sector0_to_player(
                                    &mut packets,
                                    session,
                                    &ServerMessage::XRayHit(outcome.xray),
                                );
                                if proj.shell.caliber_mm >= 20.0 {
                                    let shooter_voice = if outcome.knocked_out_now {
                                        CrewVoiceKind::TargetDestroyed
                                    } else {
                                        match outcome.kind {
                                            ImpactKind::Penetration
                                            | ImpactKind::Blowout
                                            | ImpactKind::TurretToss => CrewVoiceKind::Penetration,
                                            ImpactKind::Ricochet => CrewVoiceKind::Ricochet,
                                            ImpactKind::NonPenetration
                                            | ImpactKind::TerrainBlast => CrewVoiceKind::NonPen,
                                        }
                                    };
                                    send_sector0_to_player(
                                        &mut packets,
                                        session,
                                        &ServerMessage::VehicleCue(VehicleCueMsg {
                                            vehicle_id: proj.owner_vehicle_id,
                                            kind: VehicleCueKind::CrewVoice(shooter_voice),
                                            pos: entry_world.to_array(),
                                            intensity: 1.0,
                                        }),
                                    );
                                }
                            } else {
                                broadcast_sector0(
                                    &mut packets,
                                    sessions.iter().copied(),
                                    &ServerMessage::XRayHit(outcome.xray),
                                );
                            }
                        }

                        if outcome.detach_turret {
                            detach_vehicle_turret(
                                &mut target,
                                &catalog,
                                &mut packets,
                                &sessions,
                                seed,
                            );
                            if let Some(geo) = catalog.geo(&veh_spec_id) {
                                cached_vehicles[veh_idx]
                                    .bones
                                    .remove_bone_subtree(geo, &spec.turret.yaw_bone);
                            }
                        }

                        if outcome.knocked_out_now || outcome.crew_blast_damage > 0.0 {
                            let (blast_dmg, is_explosive) = if outcome.crew_blast_damage > 0.0 {
                                (outcome.crew_blast_damage.max(350.0), true)
                            } else {
                                (85.0, false)
                            };
                            let impulse =
                                (seg_dir.as_vec3() * 4.0 + glam::Vec3::Y * 3.0).to_array();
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

                        if outcome.ricochet_vel.is_none() {
                            if proj.shell.kind.is_explosive() && proj.shell.explosive_mass_kg > 0.25
                            {
                                // Localized HE/HEAT blast knocks off nearby exterior decorative parts
                                // (bustle bars, smoke tubes, louvers) without stripping the opposite side.
                                if let Some(deco_cubes) = catalog.deco_cubes(&veh_spec_id) {
                                    let blast_deco = collect_blast_deco_bits(
                                        deco_cubes,
                                        target.destroyed_deco_mask,
                                        &cached_vehicles[veh_idx].bones,
                                        entry_world,
                                        1.45,
                                    );
                                    target.destroyed_deco_mask |= blast_deco;
                                }
                                let rot = target.chassis.rotation();
                                let right_w = rot * glam::Vec3::X;
                                let fwd_w = rot * glam::Vec3::NEG_Z;
                                let right_xz = glam::Vec2::new(right_w.x, right_w.z)
                                    .normalize_or(glam::Vec2::X);
                                let fwd_xz = glam::Vec2::new(fwd_w.x, fwd_w.z)
                                    .normalize_or(glam::Vec2::NEG_Y);
                                let half = vehicle_hull_half_extents_m(spec);
                                explosions.write(ExplosionRequest {
                                    center: entry_world,
                                    blast_power: (proj.shell.explosive_mass_kg * 1.4)
                                        .clamp(2.5, 8.0),
                                    blast_radius_m: proj.shell.blast_radius_m,
                                    max_crater_depth: 3,
                                    exclude_player: None,
                                    shielded_footprint: Some(ShieldedVehicleFootprint {
                                        center_xz: [target.chassis.pos.x, target.chassis.pos.z],
                                        right_xz: [right_xz.x, right_xz.y],
                                        fwd_xz: [fwd_xz.x, fwd_xz.y],
                                        half_xz: [half.x, half.z],
                                        max_ground_y: (target.chassis.pos.y - 0.15).floor() as i32,
                                    }),
                                });
                            }
                            spawn_shrapnel_fragments(
                                &mut next_ids,
                                &proj.shell,
                                proj.owner_vehicle_id,
                                entry_world,
                                norm,
                                Some(target.id),
                                seed ^ 0xF1A9_0001,
                                existing_fragments,
                                &mut spawned_fragments,
                            );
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
                                &ServerMessage::ProjectileSpawn(build_projectile_spawn_msg(
                                    new_id,
                                    proj.owner_vehicle_id,
                                    &proj.shell,
                                    proj.state.pos.to_array(),
                                    proj.state.vel.as_vec3().to_array(),
                                    true,
                                )),
                            );
                        } else {
                            proj.state.alive = false;
                        }
                    } else {
                        proj.state.alive = false;
                    }
                }
            }
        } else if tn <= tw && tn <= tp && tn.is_finite() {
            if let Some((n_entity, t_hit)) = best_npc
                && let Ok((_, mut npc)) = ragdoll_npcs.get_mut(n_entity)
            {
                let hit_pos = proj.state.prev_pos + seg_dir * t_hit;
                apply_projectile_hit_to_npc(
                    &mut npc,
                    &proj.shell,
                    hit_pos,
                    seg_dir,
                    impact_speed.max(1.0),
                    proj.seed,
                );
                if proj.shell.blast_radius_m > 0.0
                    && ((proj.shell.kind.is_explosive() && proj.shell.kind != ShellKind::Aphe)
                        || proj.shell.explosive_mass_kg > 0.25)
                {
                    explosions.write(ExplosionRequest {
                        center: hit_pos,
                        blast_power: (proj.shell.explosive_mass_kg * 1.4).clamp(2.5, 8.0),
                        blast_radius_m: proj.shell.blast_radius_m,
                        max_crater_depth: 3,
                        exclude_player: None,
                        shielded_footprint: None,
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
        } else if tp <= tw && tp.is_finite() {
            if let Some((p_entity, t_hit, p_foot)) = best_player {
                let hit_pos = proj.state.prev_pos + seg_dir * t_hit;
                let rel_y = (hit_pos.y - p_foot.y) as f32;
                let hit_zone = if rel_y >= 1.42 {
                    BodyZone::Head
                } else if rel_y >= 0.98 {
                    BodyZone::Thorax
                } else if rel_y >= 0.72 {
                    BodyZone::Stomach
                } else if hit_pos.x >= p_foot.x {
                    BodyZone::LeftLeg
                } else {
                    BodyZone::RightLeg
                };
                // Players must NEVER die or get downed from 1 single MG bullet (even Head = 35 HP
                // or a simultaneous Coax 7.62 + CROWS 12.7 tap on Thorax = 85 HP); 20mm+ cannons stay lethal.
                let base_dmg = if proj.shell.caliber_mm >= 20.0 {
                    250.0
                } else if proj.shell.caliber_mm >= 12.0 {
                    26.0
                } else {
                    16.0
                };
                med_damage.write(PlayerMedicalDamageEvent {
                    player: p_entity,
                    zone: hit_zone,
                    damage: base_dmg,
                    is_explosive: proj.shell.explosive_mass_kg > 0.1,
                    impulse: (seg_dir.as_vec3() * 3.5 + glam::Vec3::Y * 1.5).to_array(),
                });
                if proj.shell.blast_radius_m > 0.0
                    && (matches!(
                        proj.shell.kind,
                        ShellKind::He
                            | ShellKind::Rocket
                            | ShellKind::GuidedRocket
                            | ShellKind::GuidedArtillery
                    ) || proj.shell.explosive_mass_kg > 0.25)
                {
                    explosions.write(ExplosionRequest {
                        center: hit_pos,
                        blast_power: (proj.shell.explosive_mass_kg * 1.4).clamp(2.5, 8.0),
                        blast_radius_m: proj.shell.blast_radius_m,
                        max_crater_depth: 3,
                        exclude_player: Some(p_entity),
                        shielded_footprint: None,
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
            let kind = if matches!(
                proj.shell.kind,
                ShellKind::He
                    | ShellKind::Rocket
                    | ShellKind::GuidedRocket
                    | ShellKind::GuidedArtillery
            ) || proj.shell.explosive_mass_kg > 0.25
            {
                explosions.write(ExplosionRequest {
                    center: vhit.pos,
                    blast_power: (proj.shell.explosive_mass_kg * 1.4).clamp(2.5, 8.0),
                    blast_radius_m: proj.shell.blast_radius_m,
                    max_crater_depth: 3,
                    exclude_player: None,
                    shielded_footprint: None,
                });
                ImpactKind::TerrainBlast
            } else {
                ImpactKind::NonPenetration
            };
            spawn_shrapnel_fragments(
                &mut next_ids,
                &proj.shell,
                proj.owner_vehicle_id,
                vhit.pos,
                vhit.normal,
                None,
                proj.seed ^ 0xF1A9_0002,
                existing_fragments,
                &mut spawned_fragments,
            );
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

        if proj.state.age_s > proj.max_age_s {
            proj.state.alive = false;
        }
    }

    if !shrapnel_decals.is_empty() {
        for chunk in shrapnel_decals.chunks(sector0_protocol::limits::MAX_DECAL_BATCH) {
            broadcast_sector0(
                &mut packets,
                sessions.iter().copied(),
                &ServerMessage::BlockDecalBatch(BlockDecalBatchMsg {
                    decals: chunk.to_vec(),
                }),
            );
        }
    }

    active.0.retain(|p| p.state.alive);
    active.0.extend(spawned_fragments);
}
