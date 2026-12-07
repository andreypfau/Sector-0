use std::collections::HashSet;

use bevy_app::{App, FixedPreUpdate, FixedUpdate, Plugin};
use bevy_ecs::entity::Entity;
use bevy_ecs::message::{Message, MessageReader, MessageWriter};
use bevy_ecs::prelude::{IntoScheduleConfigs, Query, Res, ResMut, Resource, Single, With, Without};
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_engine_player::player_network_id;
use mcrs_minecraft_engine_shared::{OutboundPlayerPacket, send_own_entity_state};
use mcrs_minecraft_engine_world::block_update::BlockSetRequest;
use mcrs_minecraft_engine_world::entity::physics::{Transform, Velocity};
use mcrs_minecraft_engine_world::entity::player::Player;
use mcrs_minecraft_engine_world::session::Owner;
use mcrs_minecraft_engine_world::tick::TickSet;
use mcrs_minecraft_engine_world::world::dimension::Dimension;
use mcrs_minecraft_engine_world::world::storage::view::{DimensionView, WorldView};
use mcrs_minecraft_game_mode::PlayerGameMode;
use mcrs_minecraft_protocol::VarInt;
use mcrs_minecraft_protocol_game::LpVec3;
use mcrs_minecraft_protocol_game::clientbound::ClientboundSetEntityMotion;
use mcrs_minecraft_simulation::BlockUpdateFlags;
use mcrs_minecraft_volume::{Access, BlockVolume, Volume};
use mcrs_voxel::{BlockPos, BlockStateId, SectionPos};
use sector0_destruct::{
    BlockStrengthClass, DecalKind, DestructWorldQuery, SectorRestoreJournal, resolve_he_explosion,
    resolve_ramming,
};
use sector0_medical::{BodyZone, LifeState};
use sector0_protocol::messages::{
    BlockDecalBatchMsg, BlockDecalEntry, DecalKind as ProtoDecalKind, ServerMessage,
};

use crate::add_dimension_scoped_plugin;
use crate::map_atlas::MapSurfaceAtlas;
use crate::medical_plugin::{PlayerMedical, PlayerMedicalDamageEvent, is_invulnerable_gamemode};
use crate::net_bridge::broadcast_sector0;
use crate::npc_plugin::{RagdollNpc, apply_blast_splash_to_npc};
use crate::vehicle_plugin::VehicleOccupant;

#[derive(Resource, Default)]
pub struct SectorRestoreJournalRes(pub SectorRestoreJournal);

/// Blocks destroyed earlier inside the current FixedUpdate tick before `TickSet::WorldWrite`
/// flushes `BlockSetRequest`, ensuring physics and rays treat them as Air immediately.
#[derive(Resource, Default)]
pub struct TickBrokenBlocks(pub HashSet<[i32; 3]>);

/// Ground footprint directly underneath a struck vehicle hull OBB, shielded from excavation
/// when an HE/HEAT shell detonates on that vehicle's armor (adjacent walls still shatter).
#[derive(Clone, Copy, Debug)]
pub struct ShieldedVehicleFootprint {
    pub center_xz: [f64; 2],
    pub right_xz: [f32; 2],
    pub fwd_xz: [f32; 2],
    pub half_xz: [f32; 2],
    pub max_ground_y: i32,
}

impl ShieldedVehicleFootprint {
    pub fn contains(&self, pos: [i32; 3]) -> bool {
        if pos[1] > self.max_ground_y {
            return false;
        }
        let dx = (f64::from(pos[0]) + 0.5 - self.center_xz[0]) as f32;
        let dz = (f64::from(pos[2]) + 0.5 - self.center_xz[1]) as f32;
        let proj_r = dx * self.right_xz[0] + dz * self.right_xz[1];
        let proj_f = dx * self.fwd_xz[0] + dz * self.fwd_xz[1];
        proj_r.abs() <= self.half_xz[0] + 0.55 && proj_f.abs() <= self.half_xz[1] + 0.55
    }
}

#[derive(Message, Clone, Copy, Debug)]
pub struct ExplosionRequest {
    pub center: glam::DVec3,
    pub blast_power: f32,
    pub blast_radius_m: f32,
    pub max_crater_depth: i32,
    pub exclude_player: Option<Entity>,
    pub shielded_footprint: Option<ShieldedVehicleFootprint>,
}

#[derive(Clone, Default)]
pub struct Sector0DestructPlugin;

impl Plugin for Sector0DestructPlugin {
    fn build(&self, app: &mut App) {
        add_dimension_scoped_plugin(app, self.clone(), |sub_app| {
            sub_app.init_resource::<SectorRestoreJournalRes>();
            sub_app.init_resource::<TickBrokenBlocks>();
            sub_app.add_message::<ExplosionRequest>();
            sub_app.add_systems(FixedPreUpdate, clear_tick_broken_blocks);
            sub_app.add_systems(
                FixedUpdate,
                process_explosions
                    .in_set(TickSet::Simulate)
                    .after(crate::ballistics_plugin::step_projectiles),
            );
        });
    }
}

fn clear_tick_broken_blocks(mut broken: ResMut<TickBrokenBlocks>) {
    broken.0.clear();
}

pub fn is_block_chunk_loaded(view: &DimensionView<'_>, bx: i32, by: i32, bz: i32) -> bool {
    view.access(SectionPos::from(BlockPos::new(bx, by, bz))) != Access::Unloaded
}

pub fn is_pos_chunk_loaded(view: &DimensionView<'_>, pos: glam::DVec3) -> bool {
    if !pos.is_finite() {
        return false;
    }
    let bx = pos.x.floor() as i32;
    let by = pos.y.floor() as i32;
    let bz = pos.z.floor() as i32;
    is_block_chunk_loaded(view, bx, by, bz)
        && is_block_chunk_loaded(view, bx, by.saturating_sub(1), bz)
}

pub fn is_block_solid(
    view: &DimensionView<'_>,
    blocks: &Blocks,
    tick_broken: Option<&HashSet<[i32; 3]>>,
    x: i32,
    y: i32,
    z: i32,
) -> bool {
    if tick_broken.is_some_and(|set| !set.is_empty() && set.contains(&[x, y, z])) {
        return false;
    }
    let Ok(state_id) = view.block(BlockPos::new(x, y, z)) else {
        return false;
    };
    if state_id == BlockStateId::AIR {
        return false;
    }
    let state = blocks.0.state(state_id);
    !blocks.0.shape(state.collision_shape).is_empty()
}

#[derive(Debug, Clone, Copy)]
pub struct VoxelRayHit {
    pub dist: f64,
    pub pos: glam::DVec3,
    pub voxel: [i32; 3],
    pub normal: glam::Vec3,
}

/// Exact 3D Amanatides-Woo voxel DDA raycast honoring `TickBrokenBlocks`.
pub fn raycast_voxels(
    view: &DimensionView<'_>,
    blocks: &Blocks,
    tick_broken: Option<&HashSet<[i32; 3]>>,
    origin: glam::DVec3,
    dir: glam::DVec3,
    max_dist: f64,
) -> Option<VoxelRayHit> {
    if !origin.is_finite() || !dir.is_finite() || !max_dist.is_finite() || max_dist <= 0.0 {
        return None;
    }
    let dir_len_sq = dir.length_squared();
    if dir_len_sq <= 1e-12 {
        return None;
    }
    let d = dir / dir_len_sq.sqrt();

    let mut vx = origin.x.floor() as i32;
    let mut vy = origin.y.floor() as i32;
    let mut vz = origin.z.floor() as i32;

    if is_block_solid(view, blocks, tick_broken, vx, vy, vz) {
        return Some(VoxelRayHit {
            dist: 0.0,
            pos: origin,
            voxel: [vx, vy, vz],
            normal: (-d).as_vec3().normalize_or_zero(),
        });
    }

    let axis_setup = |o: f64, comp: f64, v: i32| -> (i32, f64, f64) {
        if comp.abs() < 1e-12 {
            (0, f64::INFINITY, f64::INFINITY)
        } else if comp > 0.0 {
            let next_boundary = f64::from(v) + 1.0;
            (1, (next_boundary - o) / comp, 1.0 / comp)
        } else {
            let next_boundary = f64::from(v);
            (-1, (next_boundary - o) / comp, -1.0 / comp)
        }
    };

    let (sx, mut t_max_x, t_dx) = axis_setup(origin.x, d.x, vx);
    let (sy, mut t_max_y, t_dy) = axis_setup(origin.y, d.y, vy);
    let (sz, mut t_max_z, t_dz) = axis_setup(origin.z, d.z, vz);

    let max_iters = ((max_dist * 3.0) as usize).saturating_add(64).min(16_384);
    for _ in 0..max_iters {
        let (t, nx, ny, nz) = if t_max_x <= t_max_y && t_max_x <= t_max_z {
            let t = t_max_x;
            vx = vx.saturating_add(sx);
            t_max_x += t_dx;
            (t, -sx as f32, 0.0, 0.0)
        } else if t_max_y <= t_max_z {
            let t = t_max_y;
            vy = vy.saturating_add(sy);
            t_max_y += t_dy;
            (t, 0.0, -sy as f32, 0.0)
        } else {
            let t = t_max_z;
            vz = vz.saturating_add(sz);
            t_max_z += t_dz;
            (t, 0.0, 0.0, -sz as f32)
        };
        if t > max_dist {
            break;
        }
        if is_block_solid(view, blocks, tick_broken, vx, vy, vz) {
            let hit_dist = t.max(0.0);
            return Some(VoxelRayHit {
                dist: hit_dist,
                pos: origin + d * hit_dist,
                voxel: [vx, vy, vz],
                normal: glam::Vec3::new(nx, ny, nz),
            });
        }
    }
    None
}

pub fn classify_block_strength(blocks: &Blocks, state_id: BlockStateId) -> BlockStrengthClass {
    if state_id == BlockStateId::AIR {
        return BlockStrengthClass::Air;
    }
    if let Some(entry) = blocks.0.owner(state_id) {
        let name = entry.identifier.path();
        return match name {
            "air" | "void_air" | "cave_air" => BlockStrengthClass::Air,
            "bedrock" | "obsidian" | "barrier" | "command_block" | "reinforced_deepslate" => {
                BlockStrengthClass::Indestructible
            }
            _ if name.contains("fence")
                || name.contains("plank")
                || name.contains("wood")
                || name.contains("log")
                || name.contains("door") =>
            {
                BlockStrengthClass::WoodFence
            }
            _ if (name.contains("glass")
                || name.contains("leaves")
                || name.contains("tall_grass"))
                && name != "grass_block" =>
            {
                BlockStrengthClass::Fragile
            }
            "bricks" | "dirt" | "grass_block" | "coarse_dirt" | "sand" | "gravel"
            | "cobblestone" | "stone_bricks" => BlockStrengthClass::BrickWall,
            "iron_block" | "stone" | "deepslate" | "concrete" => {
                BlockStrengthClass::ReinforcedConcrete
            }
            _ => {
                let res = blocks.0.state(state_id).explosion_resistance;
                if res >= 1000.0 {
                    BlockStrengthClass::Indestructible
                } else if res >= 10.0 {
                    BlockStrengthClass::ReinforcedConcrete
                } else if res <= 1.0 {
                    BlockStrengthClass::Fragile
                } else {
                    BlockStrengthClass::BrickWall
                }
            }
        };
    }
    BlockStrengthClass::BrickWall
}

pub struct McrsDestructWorldQuery<'a> {
    pub view: &'a DimensionView<'a>,
    pub blocks: &'a Blocks,
    pub tick_broken: &'a HashSet<[i32; 3]>,
    pub shielded_footprint: Option<ShieldedVehicleFootprint>,
}

impl DestructWorldQuery for McrsDestructWorldQuery<'_> {
    fn strength(&self, pos: [i32; 3]) -> BlockStrengthClass {
        if self.tick_broken.contains(&pos) {
            return BlockStrengthClass::Air;
        }
        let Ok(state_id) = self.view.block(BlockPos::new(pos[0], pos[1], pos[2])) else {
            return BlockStrengthClass::Air;
        };
        let strength = classify_block_strength(self.blocks, state_id);
        if strength != BlockStrengthClass::Air
            && self.shielded_footprint.is_some_and(|fp| fp.contains(pos))
        {
            return BlockStrengthClass::Indestructible;
        }
        strength
    }

    fn raw_state_id(&self, pos: [i32; 3]) -> u32 {
        if self.tick_broken.contains(&pos) {
            return u32::from(BlockStateId::AIR.number());
        }
        self.view
            .block(BlockPos::new(pos[0], pos[1], pos[2]))
            .map_or_else(
                |_| u32::from(BlockStateId::AIR.number()),
                |id| u32::from(id.number()),
            )
    }
}

#[allow(clippy::too_many_arguments)]
pub fn apply_vehicle_ram(
    dimension: Entity,
    view: &DimensionView<'_>,
    blocks: &Blocks,
    journal: &mut SectorRestoreJournal,
    tick_broken: &mut TickBrokenBlocks,
    sets: &mut MessageWriter<BlockSetRequest>,
    mass_tons: f32,
    speed_mps: f32,
    swept_blocks: &[[i32; 3]],
) -> f32 {
    if swept_blocks.is_empty() || speed_mps <= 0.1 {
        return 0.0;
    }
    let query = McrsDestructWorldQuery {
        view,
        blocks,
        tick_broken: &tick_broken.0,
        shielded_footprint: None,
    };
    let result = resolve_ramming(&query, journal, mass_tons, speed_mps, swept_blocks);
    for pos in result.broken_blocks {
        tick_broken.0.insert(pos);
        sets.write(BlockSetRequest {
            dimension,
            pos: BlockPos::new(pos[0], pos[1], pos[2]),
            new_state: BlockStateId::AIR,
            flags: BlockUpdateFlags::CLIENTS,
            recursion_left: 0,
        });
    }
    result.speed_loss_mps
}

type SplashPlayerQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Owner,
        Option<&'static PlayerGameMode>,
        &'static Transform,
        &'static PlayerMedical,
        Option<&'static mut Velocity>,
    ),
    (With<Player>, Without<VehicleOccupant>),
>;

fn count_occluding_voxels(
    view: &DimensionView<'_>,
    blocks: &Blocks,
    tick_broken: &HashSet<[i32; 3]>,
    from: glam::DVec3,
    to: glam::DVec3,
    max_count: u8,
) -> u8 {
    let delta = to - from;
    let total_dist = delta.length();
    if !total_dist.is_finite() || total_dist <= 0.25 {
        return 0;
    }
    let dir = delta / total_dist;
    let mut cursor = from + dir * 0.15;
    let mut remaining = total_dist - 0.15;
    let mut count = 0_u8;
    let mut last_voxel: Option<[i32; 3]> = None;

    while remaining > 0.12 && count < max_count {
        let Some(hit) = raycast_voxels(view, blocks, Some(tick_broken), cursor, dir, remaining)
        else {
            break;
        };
        if hit.dist >= remaining - 0.12 {
            break;
        }
        if last_voxel != Some(hit.voxel) {
            count = count.saturating_add(1);
            last_voxel = Some(hit.voxel);
        }
        let step = (hit.dist + 0.35).min(remaining);
        cursor += dir * step;
        remaining -= step;
    }
    count
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn process_explosions(
    mut reader: MessageReader<ExplosionRequest>,
    dimension: Single<Entity, With<Dimension>>,
    world: WorldView,
    blocks: Option<Res<Blocks>>,
    all_players: Query<&Owner, With<Player>>,
    mut unseated_players: SplashPlayerQuery<'_, '_>,
    mut ragdoll_npcs: Query<&mut RagdollNpc>,
    mut journal: ResMut<SectorRestoreJournalRes>,
    mut tick_broken: ResMut<TickBrokenBlocks>,
    mut map_atlas: Option<ResMut<MapSurfaceAtlas>>,
    mut sets: MessageWriter<BlockSetRequest>,
    mut med_damage: MessageWriter<PlayerMedicalDamageEvent>,
    mut packets: MessageWriter<OutboundPlayerPacket>,
) {
    let Some(blocks) = blocks else {
        reader.clear();
        return;
    };
    let Some(view) = world.get(*dimension) else {
        reader.clear();
        return;
    };
    let mut batched_decals = Vec::new();
    for req in reader.read() {
        let query = McrsDestructWorldQuery {
            view: &view,
            blocks: &blocks,
            tick_broken: &tick_broken.0,
            shielded_footprint: req.shielded_footprint,
        };
        let res = resolve_he_explosion(
            &query,
            &mut journal.0,
            req.center.to_array(),
            req.blast_power,
            req.max_crater_depth,
        );
        let mut dirty_bounds: Option<(i32, i32, i32, i32)> = None;
        for pos in res.broken_blocks {
            tick_broken.0.insert(pos);
            dirty_bounds = Some(match dirty_bounds {
                Some((lo_x, lo_z, hi_x, hi_z)) => (
                    lo_x.min(pos[0]),
                    lo_z.min(pos[2]),
                    hi_x.max(pos[0]),
                    hi_z.max(pos[2]),
                ),
                None => (pos[0], pos[2], pos[0], pos[2]),
            });
            sets.write(BlockSetRequest {
                dimension: *dimension,
                pos: BlockPos::new(pos[0], pos[1], pos[2]),
                new_state: BlockStateId::AIR,
                flags: BlockUpdateFlags::CLIENTS,
                recursion_left: 0,
            });
        }
        if let (Some(atlas), Some((lo_x, lo_z, hi_x, hi_z))) =
            (map_atlas.as_deref_mut(), dirty_bounds)
        {
            atlas.mark_dirty_rect(lo_x, lo_z, hi_x, hi_z);
        }
        for decal in res.decals {
            let kind = match decal.kind {
                DecalKind::BlastScorch => ProtoDecalKind::BlastScorch,
                DecalKind::ShrapnelChips => ProtoDecalKind::ShrapnelChips,
                DecalKind::TrackRut => ProtoDecalKind::TrackRut,
                DecalKind::BloodPool => ProtoDecalKind::BloodPool,
            };
            batched_decals.push(BlockDecalEntry {
                pos: decal.pos,
                face: decal.face,
                kind,
            });
        }

        // Apply radial HE/HEAT overpressure + fragmentation + knockback to unseated infantry
        // AFTER block destruction so freshly shattered cover opens LOS cleanly.
        if req.blast_radius_m.is_finite()
            && req.blast_radius_m > 0.0
            && req.blast_power.is_finite()
            && req.blast_power > 0.0
        {
            let outer_radius = req.blast_radius_m * 1.5;
            for (p_entity, owner, gm, tf, med, velocity_opt) in &mut unseated_players {
                if req.exclude_player == Some(p_entity)
                    || med.0.life_state == LifeState::Dead
                    || is_invulnerable_gamemode(gm)
                {
                    continue;
                }
                let torso_y = if matches!(med.0.life_state, LifeState::Downed { .. }) {
                    0.45
                } else {
                    1.0
                };
                let torso = glam::DVec3::new(
                    tf.translation.x,
                    tf.translation.y + torso_y,
                    tf.translation.z,
                );
                let delta = torso - req.center;
                let dist = delta.length();
                if !dist.is_finite() || dist > f64::from(outer_radius) {
                    continue;
                }
                let occluding =
                    count_occluding_voxels(&view, &blocks, &tick_broken.0, req.center, torso, 3);
                let los_mult = match occluding {
                    0 => 1.0_f32,
                    1 | 2 => 0.25_f32,
                    _ => continue,
                };
                let factor = (1.0 - (dist as f32) / outer_radius)
                    .clamp(0.0, 1.0)
                    .powf(1.4);
                let total_dmg = req.blast_power * 68.0 * factor * los_mult;
                if total_dmg < 1.0 {
                    continue;
                }

                let horiz = glam::DVec3::new(delta.x, 0.0, delta.z);
                let horiz_dir = if horiz.length_squared() > 1e-6 {
                    horiz.normalize().as_vec3()
                } else {
                    glam::Vec3::Z
                };
                let kb_speed = (req.blast_power * 2.4 * factor * los_mult).clamp(0.0, 12.0);
                let mut impulse_mps = horiz_dir * kb_speed;
                impulse_mps.y = (kb_speed * 0.42).clamp(0.0, 5.5);
                let imp_len = impulse_mps.length();
                if imp_len > 12.0 {
                    impulse_mps *= 12.0 / imp_len;
                }
                let impulse = impulse_mps.to_array();

                // Minecraft entity motion uses blocks/tick (`m/s * 0.05`).
                let vel_bpt = bevy_math::DVec3::new(
                    f64::from(impulse[0]) * 0.05,
                    f64::from(impulse[1]) * 0.05,
                    f64::from(impulse[2]) * 0.05,
                );
                if let Some(mut vel) = velocity_opt {
                    vel.0 += vel_bpt;
                }
                let motion_pkt = ClientboundSetEntityMotion {
                    entity_id: VarInt(player_network_id(owner.0)),
                    velocity: LpVec3(vel_bpt),
                };
                send_own_entity_state(&mut packets, owner.0, &motion_pkt, "blast_knockback");

                // Distribute overpressure + fragmentation across limbs first, then vital zones,
                // so limbs record bleed/fracture before vital depletion kills the player.
                const ZONE_SHARES: [(BodyZone, f32); 6] = [
                    (BodyZone::LeftLeg, 0.09),
                    (BodyZone::RightLeg, 0.09),
                    (BodyZone::LeftArm, 0.09),
                    (BodyZone::RightArm, 0.09),
                    (BodyZone::Thorax, 0.46),
                    (BodyZone::Head, 0.18),
                ];
                for (zone, share) in ZONE_SHARES {
                    med_damage.write(PlayerMedicalDamageEvent {
                        player: p_entity,
                        zone,
                        damage: total_dmg * share,
                        is_explosive: true,
                        impulse,
                    });
                }
            }

            // Apply HE / HEAT blast splash to living ragdoll NPCs and non-obliterated corpses with voxel LOS occlusion.
            for mut npc in &mut ragdoll_npcs {
                if npc.is_obliterated() {
                    continue;
                }
                let torso_y = if matches!(
                    npc.posture,
                    sector0_protocol::messages::NpcPosture::Standing
                        | sector0_protocol::messages::NpcPosture::Leaning
                ) {
                    1.0
                } else {
                    0.45
                };
                let torso = glam::DVec3::new(npc.pos.x, npc.pos.y + torso_y, npc.pos.z);
                if (torso - req.center).length() > f64::from(outer_radius) {
                    continue;
                }
                let occluding =
                    count_occluding_voxels(&view, &blocks, &tick_broken.0, req.center, torso, 3);
                apply_blast_splash_to_npc(
                    &mut npc,
                    req.center,
                    req.blast_radius_m,
                    req.blast_power,
                    occluding,
                );
            }
        }
    }
    if !batched_decals.is_empty() {
        for chunk in batched_decals.chunks(sector0_protocol::limits::MAX_DECAL_BATCH) {
            broadcast_sector0(
                &mut packets,
                all_players.iter().map(|o| o.0),
                &ServerMessage::BlockDecalBatch(BlockDecalBatchMsg {
                    decals: chunk.to_vec(),
                }),
            );
        }
    }
}

pub fn restore_sector_blocks(
    dimension: Entity,
    blocks: &Blocks,
    journal: &mut SectorRestoreJournal,
    tick_broken: &mut TickBrokenBlocks,
    sets: &mut MessageWriter<BlockSetRequest>,
    max_blocks: usize,
) -> usize {
    let state_count = blocks.0.state_count();
    let batch = journal.drain_restore_batch(max_blocks);
    let count = batch.len();
    for (pos, raw_id) in batch {
        let Ok(num) = u16::try_from(raw_id) else {
            continue;
        };
        let Some(state) = BlockStateId::checked(num, state_count) else {
            continue;
        };
        tick_broken.0.remove(&pos);
        sets.write(BlockSetRequest {
            dimension,
            pos: BlockPos::new(pos[0], pos[1], pos[2]),
            new_state: state,
            flags: BlockUpdateFlags::CLIENTS,
            recursion_left: 0,
        });
    }
    count
}
