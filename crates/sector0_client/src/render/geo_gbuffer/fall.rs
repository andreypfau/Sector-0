//! A body owns a frozen copy of the peer's skin. The network entity may
//! respawn or leave while the original body is still in view.
pub(super) mod dropped_weapon;
mod landing;
pub(super) mod npc;
mod sequence;
mod solver;
mod temporary;
pub(crate) use dropped_weapon::DroppedWeapons;
pub(super) use temporary::Stumble;
#[cfg(test)]
pub(super) fn starting_palette(p: Pose) -> super::avatar::Palette {
    solver::start(p, false, 0., None, Vec3::ZERO).palette()
}
mod terrain;
use super::{
    ColumnStore, EntityMotion, NetworkEntities, Sector0ClientWorldState,
    peer::{Pose, Rig, Skin},
    peer_draw::PeerDraw,
    sample_voxel_light,
};
use crate::protocol_bridge::Sector0ServerEvent;
use crate::render::decal_pass::{DecalEntry, DecalKind, Sector0DecalStore};
use crate::render::vfx_pass::{Particle, ParticleKind, Sector0VfxPool};
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use glam::{DVec3, IVec3, Vec3};
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_entity_render::{EntityAssets, PlayerModel, PlayerSkin};
use mcrs_minecraft_network::client::ConnectionEnded;
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::BlockPos;
use sector0_protocol::messages::{
    BodyZone, CorpseRagdollMsg, DismembermentKind, LifeStateKind, MUTILATION_STAGE_CRUSHED,
    NpcPosture, PlayerFallCueMsg, ServerMessage, mutilation_stage,
    sync_destroyed_mask_from_mutilation,
};
use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};
use terrain::surface;

const LIMIT: usize = 64;
const HEAD_POP_SOUND_CLIP: &str = "weapon/head_pop.ogg";

#[derive(Debug, Clone, Copy)]
pub struct VehicleBloodSoakEvent {
    pub crush_pos: glam::DVec3,
    pub distance_m: f32,
}

#[derive(Resource, Default, Debug)]
pub struct VehicleBloodSoakQueue(pub Vec<VehicleBloodSoakEvent>);

#[derive(SystemParam)]
pub(super) struct FallEffects<'w> {
    pub(super) decals: ResMut<'w, Sector0DecalStore>,
    pub(super) vfx: ResMut<'w, Sector0VfxPool>,
    pub(super) sounds: MessageWriter<'w, crate::audio::SpatialSound>,
    pub(super) dropped_weapons: Option<ResMut<'w, DroppedWeapons>>,
    pub(super) blood_soak: Option<ResMut<'w, VehicleBloodSoakQueue>>,
}

#[derive(Default, Copy, Clone)]
struct Cover {
    head: bool,
    torso: bool,
}

impl Cover {
    fn capture(world: &Sector0ClientWorldState, id: u32) -> Self {
        world
            .player_gear
            .get(&id)
            .map_or_else(Self::default, |g| Self {
                head: !g.helmet_id.is_empty(),
                torso: !g.vest_id.is_empty()
                    || !g.front_plate_id.is_empty()
                    || !g.back_plate_id.is_empty(),
            })
    }

    fn protects(self, zone: BodyZone) -> bool {
        match zone {
            BodyZone::Head => self.head,
            BodyZone::Thorax | BodyZone::Stomach => self.torso,
            _ => false,
        }
    }
}

#[derive(Copy, Clone)]
pub(super) struct Flinch {
    zone: BodyZone,
    side: u8,
    age: f32,
}

impl Flinch {
    pub fn offset(self, joint: usize) -> Vec3 {
        use BodyZone::*;
        let weight = match (self.zone, joint) {
            (Head, 0..=1)
            | (Thorax, 2..=3)
            | (Stomach, 3..=4)
            | (RightArm, 5..=7)
            | (LeftArm, 8..=10)
            | (RightLeg, 11..=12)
            | (LeftLeg, 14..=15) => 1.,
            (_, 0 | 1 | 2 | 3 | 5 | 8) => 0.46,
            (_, 4 | 11 | 14) => 0.18,
            _ => 0.,
        };
        let dir = match self.side {
            0 => Vec3::Z,
            1 => Vec3::NEG_Z,
            2 => Vec3::NEG_X,
            _ => Vec3::X,
        };
        let t = (self.age / 0.34).clamp(0., 1.);
        let pulse = (t * 6.4).sin() * (1. - t).powi(2);
        (dir * 0.078 - Vec3::Y * 0.019) * pulse * weight
    }
}

// A client may receive several 20 Hz updates in the same frame. Preserve
// small corrections and smoothly bound the interpolation lag on steep drops.
fn follow_height(current: f64, target: f64) -> f64 {
    // Never let a fallen body sit below the authoritative server floor (curbs/steps).
    if target > current + 0.015 {
        return target;
    }
    let d = current - target;
    let excess = d.abs() - 0.10;
    if excess <= 0. {
        return current;
    }
    target + d.signum() * (0.10 + 0.21 * excess / (0.21 + excess))
}

struct Fallen {
    initial_variant: Option<usize>,
    visible: bool,
    resume: bool,
    landing: landing::Landing,
    cover: Cover,
    id: u32,
    owner: u32,
    seq: u32,
    last_direct: Option<(BodyZone, u8, f32)>,
    elapsed: f32,
    origin: DVec3,
    root_target: DVec3,
    root_ms: u16,
    blend_left: f32,
    skin: Skin,
    body: solver::Body,
    pool: Pool,
    splatter: Option<DVec3>,
    destroyed_mask: u8,
    mutilation_mask: u16,
    crushed: bool,
    head_pop_played: bool,
    impact_foley_until: f32,
    arterial_accum: f32,
}
struct Snapshot {
    pose: Pose,
    skin: Skin,
    yaw: f32,
    cover: Cover,
    weapon_id: String,
    vel: Vec3,
}
struct Pending {
    rag: CorpseRagdollMsg,
    cue: Option<PlayerFallCueMsg>,
    id: Option<u32>,
    wait: f32,
    snapshot: Option<Snapshot>,
}
#[derive(Resource, Default)]
pub(crate) struct Bodies {
    flinches: HashMap<u32, Flinch>,
    wounds: HashMap<u32, Vec<(BodyZone, u8, u8, u8)>>,
    skin_cache: Mutex<HashMap<u32, (u64, Skin)>>,
    cues: HashMap<u32, (PlayerFallCueMsg, f32)>,
    pending: VecDeque<Pending>,
    list: VecDeque<Fallen>,
    sequence: sequence::Sequence,
    gore_bursts: Vec<(DVec3, Vec3, u8, bool, u32)>,
    head_pop_sounds: Vec<(DVec3, u32)>,
    weapon_drops: Vec<(String, DVec3, Vec3, f32, f32, u32)>,
}

fn is_unhelmeted_head_pop(
    cover: Cover,
    destroyed_mask: u8,
    mutilation_mask: u16,
    crushed: bool,
) -> bool {
    !cover.head
        && !crushed
        && ((destroyed_mask & 0x01) != 0
            || mutilation_stage(mutilation_mask, BodyZone::Head) > 0)
}

pub(super) fn dead(world: &Sector0ClientWorldState, eid: u32) -> bool {
    world
        .player_medical
        .get(&eid)
        .is_some_and(|m| m.life_state == LifeStateKind::Dead)
}

impl Bodies {
    pub(crate) fn report(&self) -> Vec<serde_json::Value> {
        self.list
            .iter()
            .map(|f| {
                serde_json::json!({
                    "id":f.id,"owner":f.owner,"seq":f.seq,"draw":f.visible,
                    "elapsed":f.elapsed,"motion":f.body.age,"pos":f.origin.to_array(),
                    "server_pos":f.root_target.to_array(),"server_ms":f.root_ms,
                    "stagger":f.initial_variant,
                    "joints":f.body.joints().map(|p| (f.origin+p.as_dvec3()).to_array()),
                    "chest":(f.origin+f.body.chest().as_dvec3()).to_array(),
                    "feet":f.body.feet().map(|p| (f.origin+p.as_dvec3()).to_array()),
                    "settled":f.body.settled(),
                })
            })
            .collect()
    }
    pub(super) fn flinch(&self, id: u32) -> Option<Flinch> {
        self.flinches.get(&id).copied()
    }

    /// Applies visible pixel blood/wound stains onto a living player's 64×64 skin copy
    /// from both incoming hit cues and live `MedicalDetailedState` wounds, reusing a cached
    /// painted `Skin` whenever the base skin key and wound set hash unchanged.
    pub(super) fn apply_wounds(
        &self,
        id: u32,
        world: &Sector0ClientWorldState,
        skin: &mut Skin,
    ) {
        let mut marks = [(BodyZone::Thorax, 0_u8, 0_u8, 0_u8); 12];
        let mut count = 0_usize;
        if let Some(det) = world.player_medical_detailed.get(&id) {
            'med: for z in &det.zones {
                for w in &z.wounds {
                    if count >= marks.len() {
                        break 'med;
                    }
                    // Paint bleeding, shrapnel, and burn wounds visibly on skin.
                    if matches!(w.kind, 0 | 1 | 3 | 4) {
                        let u = (w.surface_u.clamp(0.0, 0.999) * 255.0) as u8;
                        let v = (w.surface_v.clamp(0.0, 0.999) * 255.0) as u8;
                        marks[count] = (z.zone, w.surface_side, u, v);
                        count += 1;
                    }
                }
            }
        }
        if let Some(hit_marks) = self.wounds.get(&id) {
            for &mark in hit_marks {
                if count >= marks.len() {
                    break;
                }
                marks[count] = mark;
                count += 1;
            }
        }
        if count == 0 {
            return;
        }
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        skin.key.hash(&mut hasher);
        skin.slim.hash(&mut hasher);
        for &(zone, side, u, v) in &marks[..count] {
            (zone as u8, side, u, v).hash(&mut hasher);
        }
        let hash = hasher.finish();
        if let Ok(cache) = self.skin_cache.lock()
            && let Some((cached_hash, cached_skin)) = cache.get(&id)
            && *cached_hash == hash
        {
            *skin = cached_skin.clone();
            return;
        }
        for &(zone, side, u, v) in &marks[..count] {
            paint_wound_mark(skin, zone, side, u, v);
        }
        if let Ok(mut cache) = self.skin_cache.lock() {
            if cache.len() >= LIMIT * 2 && !cache.contains_key(&id) {
                cache.clear();
            }
            cache.insert(id, (hash, skin.clone()));
        }
    }

    /// Prunes wound stains and painted skin cache entries for players who disconnected,
    /// left tracking view, died, or healed completely.
    pub(super) fn prune_wounds(
        &mut self,
        world: &Sector0ClientWorldState,
        is_present: impl Fn(u32) -> bool,
    ) {
        self.wounds.retain(|id, _| {
            if !is_present(*id) || dead(world, *id) {
                return false;
            }
            if let Some(m) = world.player_medical.get(id) {
                let full = m.zones.iter().all(|z| !z.bleeding && z.hp >= z.max_hp - 0.5);
                if full {
                    return false;
                }
            }
            true
        });
        if let Ok(mut cache) = self.skin_cache.lock() {
            cache.retain(|id, _| {
                if !is_present(*id) || dead(world, *id) {
                    return false;
                }
                let has_hit_wounds = self.wounds.get(id).is_some_and(|m| !m.is_empty());
                let has_med_wounds = world.player_medical_detailed.get(id).is_some_and(|det| {
                    det.zones
                        .iter()
                        .any(|z| z.wounds.iter().any(|w| matches!(w.kind, 0 | 1 | 3 | 4)))
                });
                has_hit_wounds || has_med_wounds
            });
        }
    }
    pub(super) fn extract(&self, columns: Option<&ColumnStore>, out: &mut Vec<PeerDraw>) {
        for f in self.list.iter().filter(|f| f.visible) {
            let center = f.origin + f.body.chest().as_dvec3();
            let (block, sky) = sample_voxel_light(columns, center.to_array());
            let mut skin = f.skin.clone();
            if f.destroyed_mask != 0 || f.mutilation_mask != 0 || f.crushed {
                skin.key
                    .push_str(&format!(":d{:02x}:m{:04x}", f.destroyed_mask, f.mutilation_mask));
            }
            if f.crushed {
                skin.key.push_str(":c");
            }
            out.push(PeerDraw {
                local: None,
                flinch: None,
                fallen: Some(Box::new(f.body.palette())),
                skin,
                pose: Pose::default(),
                entity: f.id,
                pos: f.origin.to_array(),
                yaw: 0.,
                weapon: String::new(),
                attachments: Default::default(),
                light: [block, sky],
                length: 0.,
                destroyed_mask: f.destroyed_mask,
                mutilation_mask: f.mutilation_mask,
                crushed: f.crushed,
            });
        }
    }

    fn receive(&mut self, msg: &ServerMessage, world: &Sector0ClientWorldState) {
        match msg {
            ServerMessage::PlayerImpactCue {
                entity_id,
                corpse_id,
                event_seq,
                zone,
                side,
            } => {
                if *corpse_id == 0 {
                    if self.flinches.len() < LIMIT
                        && !dead(world, *entity_id)
                        && !Cover::capture(world, *entity_id).protects(*zone)
                    {
                        self.flinches.insert(
                            *entity_id,
                            Flinch {
                                zone: *zone,
                                side: *side,
                                age: 0.,
                            },
                        );
                        let seed = event_seq.wrapping_mul(73) ^ (u16::from(*side) * 41);
                        let u = 48u8.saturating_add((seed % 160) as u8);
                        let v = 40u8.saturating_add(((seed >> 3) % 168) as u8);
                        let list = self.wounds.entry(*entity_id).or_default();
                        if list.len() >= 10 {
                            list.remove(0);
                        }
                        list.push((*zone, *side, u, v));
                    }
                } else {
                    self.impact(*entity_id, *corpse_id, *event_seq, *zone, *side);
                }
            }
            ServerMessage::PlayerFallCue(c) => {
                if self.cues.len() < LIMIT {
                    self.cues.insert(c.entity_id, (*c, 0.));
                }
            }
            ServerMessage::CorpseRagdoll(c) => self.ragdoll(c),
            ServerMessage::CorpsePostMortemUpdate(u) => self.update(*u),
            _ => {}
        }
    }

    fn spawn_ready(&mut self, vfx: &mut Sector0VfxPool) {
        for _ in 0..self.pending.len() {
            let Some(mut pending) = self.pending.pop_front() else {
                break;
            };
            let Some(id) = pending.id else {
                self.pending.push_back(pending);
                continue;
            };
            let Some(Snapshot {
                pose,
                mut skin,
                yaw,
                cover,
                weapon_id,
                vel,
            }) = pending.snapshot.take()
            else {
                self.pending.push_back(pending);
                continue;
            };
            let c = pending.rag;
            let origin = DVec3::from_array(c.pos);
            let mut pose = pose;
            let mut yaw = yaw;
            let mut age = pending.wait;
            let mut seq = 1;
            if let Some(b) = c.binding {
                yaw = b.yaw_rad;
                age += f32::from(b.age_ms) / 1000.;
                seq = u32::from(b.event_seq);
                if b.age_ms > 0 {
                    pose = Pose::default();
                }
                if b.prone {
                    pose.prone = 1.;
                }
            }
            let pattern = c
                .binding
                .and_then(|b| b.stagger)
                .map(u32::from)
                .or_else(|| reaction(pending.cue, pose, id));
            let impulse = Vec3::from_array(c.impulse);
            let mut body = solver::start(pose, skin.slim, yaw, pattern, impulse);
            if c.binding.is_some() {
                body.follow_server_root(false);
            }
            let splatter = pending.cue.map(|cue| {
                stain(&mut skin, cue);
                let point = origin + body.contact(solver::zone(cue.zone), cue.side).as_dvec3();
                drops(vfx, point, id);
                point
            });
            let mutilation_mask = c.binding.map_or(0, |b| b.mutilation_mask);
            let mut destroyed_mask = (c.binding.map_or(0, |b| b.destroyed_mask)
                | sync_destroyed_mask_from_mutilation(0, mutilation_mask))
                & 0x7F;
            if let Some(z) = c.destroyed_zone {
                destroyed_mask |= 1u8 << (z as u8);
            }
            let crushed = c.dismemberment == DismembermentKind::Crushed;
            let obliterated = c.dismemberment == DismembermentKind::FullBlastScatter;
            let intact = c.dismemberment == DismembermentKind::IntactRagdoll
                && destroyed_mask == 0
                && mutilation_mask == 0;
            let is_cns_headshot = pending.cue.is_some_and(|cue| cue.zone == BodyZone::Head);
            if intact
                && age < 0.6
                && (pattern.is_some() || (!is_cns_headshot && impulse.length() < 4.5))
            {
                body.enable_agonal_twitches(id.wrapping_mul(0x9e37_79b9) ^ seq);
            }
            if age < 0.6 && !weapon_id.is_empty() {
                let right = glam::Quat::from_rotation_y(yaw) * Vec3::X;
                let hand_local = body.joints()[5];
                let hand_pos = if hand_local.is_finite() {
                    origin + hand_local.as_dvec3()
                } else {
                    origin + (Vec3::Y * 1.1 + right * 0.25).as_dvec3()
                };
                let drop_vel = vel * 0.65 + right * 0.9 + Vec3::Y * 0.7;
                let seed = id ^ seq;
                let delay_s = weapon_drop_delay(body.variant(), seed);
                self.weapon_drops
                    .push((weapon_id, hand_pos, drop_vel, yaw, delay_s, seed));
            }
            let active_mutilation = mutilation_active_zone_bits(mutilation_mask);
            let head_pop =
                is_unhelmeted_head_pop(cover, destroyed_mask, mutilation_mask, crushed);
            if age < 0.6 && (destroyed_mask != 0 || active_mutilation != 0 || crushed || obliterated)
            {
                let mut burst_mask = destroyed_mask | active_mutilation;
                if obliterated {
                    burst_mask |= 0x80;
                }
                let pal = body.palette();
                let gore_pos = gore_origin_for_mask(origin, Some(&pal), burst_mask, crushed);
                self.gore_bursts.push((
                    gore_pos,
                    impulse,
                    burst_mask,
                    crushed,
                    id ^ seq,
                ));
                if head_pop {
                    let head_pos = gore_origin_for_mask(origin, Some(&pal), 0x01, false);
                    self.head_pop_sounds.push((head_pos, id ^ seq));
                }
            }
            let mut fallen = Fallen {
                initial_variant: body.variant(),
                visible: true,
                resume: age > 0.1,
                landing: landing::Landing::default(),
                cover,
                id,
                owner: c.entity_id,
                seq,
                last_direct: None,
                elapsed: age,
                origin,
                root_target: origin,
                root_ms: c.binding.map_or(0, |b| b.age_ms),
                blend_left: 0.,
                skin,
                body,
                pool: if c.spawn_blood_pool {
                    Pool::Waiting
                } else {
                    Pool::Done
                },
                splatter,
                destroyed_mask,
                mutilation_mask,
                crushed,
                head_pop_played: head_pop,
                impact_foley_until: 0.,
                arterial_accum: 0.,
            };
            self.sequence.replay(&mut fallen);
            if self.list.len() >= LIMIT {
                self.list.pop_front();
            }
            self.list.push_back(fallen);
        }
    }
}

fn reaction(cue: Option<PlayerFallCueMsg>, pose: Pose, id: u32) -> Option<u32> {
    cue.filter(|c| {
        c.upright && matches!(c.zone, BodyZone::Thorax | BodyZone::Stomach) && pose.prone < 0.25
    })
    .map(|_| id.wrapping_sub(1) % 3)
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(super) fn step(
    time: Res<Time>,
    mut events: MessageReader<Sector0ServerEvent>,
    mut ended: MessageReader<ConnectionEnded>,
    mut bodies: ResMut<Bodies>,
    local: Res<super::local::Body>,
    network: Option<Res<NetworkEntities>>,
    assets: Option<Res<EntityAssets>>,
    world: Res<Sector0ClientWorldState>,
    players: Query<(
        &EntityMotion,
        Option<&Rig>,
        Option<&PlayerSkin>,
        Option<&PlayerModel>,
    )>,
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    mut fx: FallEffects,
) {
    if ended.read().count() > 0 {
        *bodies = Bodies::default();
        fx.decals.decals.retain(|d| d.kind != DecalKind::BloodDecal);
        if let Some(soak) = fx.blood_soak.as_deref_mut() {
            soak.0.clear();
        }
        events.clear();
        return;
    }
    let dt = time.delta_secs();
    bodies.age(dt);
    bodies.cues.retain(|_, (_, age)| {
        *age += dt;
        *age < 0.5
    });
    bodies.flinches.retain(|_, f| {
        f.age += dt;
        f.age < 0.34
    });
    for ev in events.read() {
        bodies.receive(&ev.message, &world);
    }
    let Some(assets) = assets else {
        return;
    };
    // Freeze the original peer even if confirmation comes after a respawn.
    for pending in &mut bodies.pending {
        if pending.snapshot.is_some() {
            continue;
        }
        let c = &pending.rag;
        let fresh = c.binding.is_none_or(|b| b.age_ms < 600);
        let remote_weapon = if fresh {
            world
                .remote_weapon_visuals
                .get(&c.entity_id)
                .map(|v| v.weapon_id.as_str())
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
        } else {
            None
        };
        if c.binding.is_none_or(|b| b.age_ms == 0)
            && let Some((pose, yaw, skin)) = local.fall_pose(c.entity_id)
        {
            let weapon_id = remote_weapon
                .or_else(|| {
                    world
                        .local_weapon
                        .as_ref()
                        .map(|w| w.weapon_id.as_str())
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned)
                })
                .unwrap_or_default();
            pending.snapshot = Some(Snapshot {
                cover: Cover::capture(&world, c.entity_id),
                skin,
                pose,
                yaw,
                weapon_id,
                vel: Vec3::ZERO,
            });
            continue;
        }
        let peer = network
            .as_ref()
            .and_then(|n| n.get(c.entity_id as i32))
            .and_then(|e| players.get(e).ok());
        let rig = peer.and_then(|p| p.1);
        let yaw = std::f32::consts::PI - peer.map_or(0., |p| p.0.current.yaw.to_radians());
        let slim = matches!(peer.and_then(|p| p.3), Some(PlayerModel::Slim));
        let Some(skin) = rig
            .map(|r| r.skin.clone())
            .or_else(|| Skin::resolve(&assets, peer.and_then(|p| p.2), slim))
        else {
            continue;
        };
        let mut pose = rig.map(|r| r.pose).unwrap_or_default();
        match world.player_stances.get(&c.entity_id).map(|s| s.stance) {
            Some(2) => pose.prone = 1.,
            Some(1) => pose.crouch = 1.,
            _ => {}
        }
        let vel = peer.map_or(Vec3::ZERO, |p| {
            let cur = DVec3::from_array(p.0.frame_position(1.0).to_array());
            let prev = DVec3::from_array(p.0.frame_position(0.0).to_array());
            ((cur - prev).as_vec3() * 20.0).clamp_length_max(7.5)
        });
        pending.snapshot = Some(Snapshot {
            cover: Cover::capture(&world, c.entity_id),
            skin,
            pose,
            yaw,
            weapon_id: remote_weapon.unwrap_or_default(),
            vel,
        });
    }
    bodies.spawn_ready(&mut fx.vfx);
    let bodies_mut = &mut *bodies;
    for f in &mut bodies_mut.list {
        if !f.head_pop_played
            && is_unhelmeted_head_pop(f.cover, f.destroyed_mask, f.mutilation_mask, f.crushed)
        {
            f.head_pop_played = true;
            let pal = f.body.palette();
            let head_pos = gore_origin_for_mask(f.origin, Some(&pal), 0x01, false);
            bodies_mut.head_pop_sounds.push((head_pos, f.id ^ f.seq));
        }
    }
    for (pos, seed) in bodies_mut.head_pop_sounds.drain(..) {
        fx.sounds.write(crate::audio::SpatialSound {
            npc_fall: None,
            clip: Cow::Borrowed(HEAD_POP_SOUND_CLIP),
            pos,
            gain: 0.92,
            rate: 0.94 + 0.02 * ((seed % 7) as f32),
        });
    }
    if let Some(dropped) = fx.dropped_weapons.as_deref_mut() {
        for (weapon_id, pos, vel, yaw, delay_s, seed) in bodies.weapon_drops.drain(..) {
            dropped.spawn(&weapon_id, pos, vel, yaw, delay_s, seed);
        }
    } else {
        bodies.weapon_drops.clear();
    }
    // Prune wound stains and cached wounded skins when players leave view, disconnect, die, or heal.
    let local_id = local.active_id();
    let net_ref = network.as_deref();
    bodies.prune_wounds(&world, |id| {
        if local_id == Some(id) {
            return true;
        }
        match net_ref {
            Some(net) => net.get(id as i32).is_some(),
            None => {
                world.player_medical.contains_key(&id)
                    || world.player_medical_detailed.contains_key(&id)
            }
        }
    });
    let terrain = columns.as_deref().zip(blocks.as_deref());
    for (gore_pos, dir, mask, crushed, seed) in bodies.gore_bursts.drain(..) {
        spawn_dismemberment_gore(
            &mut fx.vfx,
            &mut fx.decals,
            terrain,
            gore_pos,
            dir,
            mask,
            crushed,
            seed,
            fx.blood_soak.as_deref_mut(),
        );
    }
    let mut solids = Vec::new();
    for f in &mut bodies.list {
        let at = f.origin;
        // Never feed an unloaded chunk to the solver as empty air. A peer can
        // cross the tracking boundary several times during a body's lifetime.
        f.visible = terrain.is_some_and(|(cols, _)| {
            let p = at.floor().as_ivec3();
            [-2, 2].into_iter().all(|x| {
                [-2, 2]
                    .into_iter()
                    .all(|z| cols.block(BlockPos::new(p.x + x, p.y, p.z + z)).is_ok())
            })
        });
        if !f.visible {
            f.resume = true;
            continue;
        }
        if let Some((cols, blocks)) = terrain {
            if f.resume {
                // Recover a settled pose on first sight, silently and without
                // applying the current live player's post-respawn movement.
                let mut missing = (f.elapsed - f.body.age).clamp(0., 4.);
                while missing > 0.001 && !f.body.settled() {
                    let step = missing.min(0.1);
                    solids.clear();
                    terrain::collect(cols, blocks, at, f.body.bounds(step), &mut solids);
                    f.body.advance_on(step, &solids);
                    missing -= step;
                }
                f.body.impact = None;
                f.resume = false;
            }
            solids.clear();
            terrain::collect(cols, blocks, at, f.body.bounds(dt), &mut solids);
            let before = f.body.landing_points();
            f.body.advance_on(dt, &solids);
            let has_helmet = f.cover.head
                && (f.destroyed_mask & 0x01) == 0
                && mutilation_stage(f.mutilation_mask, BodyZone::Head) == 0;
            emit_body_impact_foley(
                cols,
                blocks,
                at,
                &mut f.body,
                &mut f.landing,
                &mut f.impact_foley_until,
                before,
                dt,
                f.id,
                has_helmet,
                &mut fx.vfx,
                &mut fx.sounds,
            );
            tick_throat_arterial_spray(
                &mut fx.vfx,
                at,
                &f.body,
                f.initial_variant,
                &mut f.arterial_accum,
                dt,
                f.id ^ f.seq,
            );
        }
        if f.body.age > 0.46
            && let Some(point) = f.splatter.take()
            && let Some((cols, blocks)) = terrain
        {
            // Only land the low droplets. Each mark requires its own solid voxel.
            for i in 0..5 {
                let angle = i as f64 * 2.4 + f64::from(f.id % 113);
                let radius = 0.25 + i as f64 * 0.094;
                let at = point + DVec3::new(angle.sin(), 0., angle.cos()) * radius;
                if let Some((b, top)) = surface(cols, blocks, at)
                    && !landing::wet(cols, blocks, at.with_y(top + 0.02))
                {
                    let mut mark = ground_mark(at.with_y(top), b, angle as f32);
                    let r = 0.057 + 0.021 * (i % 3) as f32;
                    mark.half_extents = [r, 0.06, r * 1.35];
                    mark.alpha = 0.78;
                    fx.decals.push(mark);
                }
            }
        }
        let mut landing = None;
        if matches!(f.pool, Pool::Waiting)
            && (f.body.settled() || f.body.age > 2.15)
            && let Some((cols, blocks)) = terrain
        {
            let at = at + f.body.chest().as_dvec3();
            if let Some((b, top)) = surface(cols, blocks, at)
                && (at.y - top).abs() < 0.45
                && !landing::wet(cols, blocks, at.with_y(top + 0.02))
            {
                landing = Some((at.with_y(top), b));
            }
        }
        f.pool.tick(&mut fx.decals, f.id, dt, landing);
    }
    bodies.list.retain(|f| f.body.chest().y > -256.);
}

// Paint only a body-local copy, including the optional outer skin layer.
// The texture key describes the actual mark, so respawning reuses clean pixels.
fn stain(skin: &mut Skin, c: PlayerFallCueMsg) {
    paint_wound_mark(skin, c.zone, c.side, c.u, c.v);
}

pub(super) fn paint_wound_mark(skin: &mut Skin, zone: BodyZone, side: u8, u_q: u8, v_q: u8) {
    let arm = if skin.slim { 3 } else { 4 };
    let (layers, w, h, top) = match zone {
        BodyZone::Head => ([(0, 0), (32, 0)], 8, 8, 0),
        BodyZone::Thorax => ([(16, 16), (16, 32)], 8, 6, 0),
        BodyZone::Stomach => ([(16, 16), (16, 32)], 8, 6, 6),
        BodyZone::RightArm => ([(40, 16), (40, 32)], arm, 12, 0),
        BodyZone::LeftArm => ([(32, 48), (48, 48)], arm, 12, 0),
        BodyZone::RightLeg => ([(0, 16), (0, 32)], 4, 12, 0),
        BodyZone::LeftLeg => ([(16, 48), (0, 48)], 4, 12, 0),
    };
    let d = if zone == BodyZone::Head { 8 } else { 4 };
    let (x, width) = match side {
        0 => (d, w),
        1 => (d * 2 + w, w),
        2 => (0, d),
        _ => (w + d, d),
    };
    let u = usize::from(u_q) * width / 256;
    let v = usize::from(v_q) * h / 256;
    skin.key
        .push_str(&format!(":w:{:?}:{}:{u}:{v}", zone, side));
    let px = Arc::make_mut(&mut skin.pixels);
    for (ox, oy) in layers {
        for y in 0..h {
            for i in 0..width {
                let dx = i.abs_diff(u);
                let dy = y.abs_diff(v);
                let dist = dx * dx + dy * dy;
                let noise = (i * 17 + y * 7 + i * y * 3) % 5;
                if dist > 3 + noise && !(i == u && y > v && dy <= 4) {
                    continue;
                }
                let base = ((oy + d + top + y) * 64 + ox + x + i) * 4;
                if px[base + 3] == 0 {
                    continue;
                }
                let r = if dist <= 1 { 97 } else { 126 + noise as u8 * 6 };
                px[base..base + 3].copy_from_slice(&[r, 12 + noise as u8, 17]);
            }
        }
    }
}

fn drops(vfx: &mut Sector0VfxPool, origin: DVec3, id: u32) {
    for i in 0..18 {
        let a = i as f32 * 2.4 + (id % 113) as f32;
        let s = 0.46 + (i % 6) as f32 * 0.23;
        vfx.push(Particle {
            pos_world: origin.to_array(),
            vel: [s * a.sin(), 0.18 + (i % 5) as f32 * 0.27, s * a.cos()],
            size: 0.025 + 0.009 * (i % 4) as f32,
            grow_rate: -0.016,
            color_hdr: [0.29, 0.008, 0.012],
            alpha: 0.95,
            kind: ParticleKind::VoxelClod,
            rot_rad: a,
            gravity: 9.81,
            drag: 0.45,
            age: 0.,
            lifetime: 0.25 + 0.05 * (i % 6) as f32,
            soft_fade: 0.04,
        });
    }
}
fn ground_mark(at: DVec3, b: IVec3, seed: f32) -> DecalEntry {
    DecalEntry {
        pos_world: [at.x, at.y + 0.005, at.z],
        yaw_rad: seed,
        normal: [0., 1., 0.],
        half_extents: [0.16, 0.09, 0.14],
        kind: DecalKind::BloodDecal,
        color: [0.23, 0.007, 0.012],
        alpha: 0.91,
        seed,
        support_block: Some(bevy::math::IVec3::from_array(b.to_array())),
        support_state: None,
    }
}

pub(super) fn gore_origin_for_mask(
    pos: DVec3,
    palette: Option<&super::avatar::Palette>,
    newly_mask: u8,
    crushed: bool,
) -> DVec3 {
    let (bone_idx, fallback_y) =
        if (newly_mask & 0x01) != 0 && (!crushed || (newly_mask & 0x06) == 0) {
            (0usize, if crushed { 0.18 } else { 1.55 })
        } else if (newly_mask & 0x06) != 0 && (crushed || newly_mask.count_ones() > 1) {
            (2usize, if crushed { 0.18 } else { 0.85 })
        } else if (newly_mask & 0x10) != 0 {
            (5usize, if crushed { 0.16 } else { 1.25 })
        } else if (newly_mask & 0x08) != 0 {
            (8usize, if crushed { 0.16 } else { 1.25 })
        } else if (newly_mask & 0x40) != 0 {
            (11usize, if crushed { 0.14 } else { 0.55 })
        } else if (newly_mask & 0x20) != 0 {
            (14usize, if crushed { 0.14 } else { 0.55 })
        } else {
            (2usize, if crushed { 0.18 } else { 0.85 })
        };
    if let Some(p) = palette {
        let local = p[bone_idx].w_axis.truncate();
        if local.is_finite() {
            let adj = if crushed {
                Vec3::new(
                    local.x * 1.28,
                    (local.y * 0.19).clamp(0.10, 0.26),
                    local.z * 1.28,
                )
            } else {
                local
            };
            return pos + adj.as_dvec3();
        }
    }
    pos + DVec3::Y * fallback_y
}

pub(super) fn weapon_drop_delay(variant: Option<usize>, seed: u32) -> f32 {
    match variant {
        Some(0 | 1 | 2 | 4 | 7 | 8 | 9 | 11 | 13) => {
            0.10 + ((seed.wrapping_mul(37)) % 7) as f32 * 0.01
        }
        _ => 0.0,
    }
}

pub(super) fn joint_pos_for_zone(body: &solver::Body, zone: BodyZone) -> Vec3 {
    let j = body.joints();
    match zone {
        BodyZone::Head => j[2],
        BodyZone::Thorax => j[1].lerp(j[0], 0.26),
        BodyZone::Stomach => j[1].lerp(j[0], 0.75),
        BodyZone::RightArm => j[4],
        BodyZone::LeftArm => j[7],
        BodyZone::RightLeg => j[10],
        BodyZone::LeftLeg => j[13],
    }
}

pub(super) fn mutilation_active_zone_bits(mask: u16) -> u8 {
    let mut bits = 0u8;
    for zone_idx in 0..7u8 {
        if ((mask >> (zone_idx * 2)) & 0b11) != 0 {
            bits |= 1u8 << zone_idx;
        }
    }
    bits
}

/// Monotonically merges per-zone 2-bit mutilation stages and preserves non-zero quadrant bits,
/// returning `(escalated_zone_bits, newly_crushed_zone)`.
pub(super) fn merge_mutilation_mask(current: &mut u16, incoming: u16) -> (u8, bool) {
    let mut escalated_bits = 0u8;
    let mut newly_crushed_zone = false;
    let mut next = *current & 0x3FFF;
    for zone_idx in 0..7u8 {
        let shift = zone_idx * 2;
        let cur_stage = ((*current >> shift) & 0b11) as u8;
        let inc_stage = ((incoming >> shift) & 0b11) as u8;
        if inc_stage > cur_stage {
            escalated_bits |= 1u8 << zone_idx;
            if inc_stage == MUTILATION_STAGE_CRUSHED {
                newly_crushed_zone = true;
            }
            next = (next & !(0b11u16 << shift)) | (u16::from(inc_stage) << shift);
        }
    }
    let inc_quad = incoming & 0xC000;
    let cur_quad = *current & 0xC000;
    *current = next | if inc_quad != 0 { inc_quad } else { cur_quad };
    (escalated_bits, newly_crushed_zone)
}

pub(super) fn tick_throat_arterial_spray(
    vfx: &mut Sector0VfxPool,
    origin: DVec3,
    body: &solver::Body,
    variant: Option<usize>,
    accum: &mut f32,
    dt: f32,
    seed: u32,
) {
    if variant != Some(11) || body.age >= 1.1 || !dt.is_finite() || dt <= 0.0 {
        return;
    }
    *accum += dt.min(0.1);
    const PULSE_INTERVAL_S: f32 = 0.055;
    if *accum < PULSE_INTERVAL_S {
        return;
    }
    *accum -= PULSE_INTERVAL_S;
    let j = body.joints();
    let neck_world = origin + j[1].as_dvec3();
    if !neck_world.is_finite() {
        return;
    }
    let up = (j[1] - j[0]).normalize_or(Vec3::Y);
    let right = (j[3] - j[6]).normalize_or(Vec3::X);
    let forward = up.cross(right).normalize_or(Vec3::NEG_Z);
    let pulse = 0.55 + 0.45 * (body.age * 16.0).sin().max(0.0);
    let mut rng = seed
        .wrapping_mul(0x9e37_79b9)
        .wrapping_add((body.age * 1000.0) as u32);
    let mut next_f32 = || -> f32 {
        rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        ((rng >> 8) as f32) * (1.0 / 16_777_216.0)
    };
    for _ in 0..4 {
        let vel = forward * (1.1 + 1.5 * pulse + next_f32() * 0.7)
            + right * ((next_f32() - 0.5) * 0.9)
            + Vec3::Y * (0.50 + 0.85 * pulse + next_f32() * 0.4);
        vfx.push(Particle {
            pos_world: neck_world.to_array(),
            vel: vel.to_array(),
            size: 0.018 + 0.012 * next_f32(),
            grow_rate: -0.014,
            color_hdr: [0.42, 0.008, 0.012],
            alpha: 0.96,
            kind: ParticleKind::VoxelClod,
            rot_rad: next_f32() * std::f32::consts::TAU,
            gravity: 9.81,
            drag: 0.48,
            age: 0.0,
            lifetime: 0.26 + 0.18 * next_f32(),
            soft_fade: 0.04,
        });
    }
}

fn probe_impact_surface_clip(
    cols: &ColumnStore,
    blocks: &Blocks,
    world_pos: DVec3,
) -> (&'static str, bool) {
    if landing::wet(cols, blocks, world_pos + DVec3::Y * 0.02)
        || landing::wet(cols, blocks, world_pos - DVec3::Y * 0.08)
    {
        return ("player/feedback/fall_water.ogg", true);
    }
    let v = (world_pos - DVec3::Y * 0.04).floor().as_ivec3();
    let name = cols
        .block(BlockPos::new(v.x, v.y, v.z))
        .ok()
        .and_then(|id| blocks.owner(id))
        .map_or("", |b| b.identifier.path());
    let clip = if [
        "dirt",
        "grass_block",
        "sand",
        "gravel",
        "mud",
        "soil",
        "clay",
        "podzol",
        "path",
        "snow",
    ]
    .iter()
    .any(|s| name.contains(s))
        && !name.contains("sandstone")
    {
        "player/feedback/fall_earth.ogg"
    } else if ["iron", "copper", "anvil", "metal", "steel", "gold_block"]
        .iter()
        .any(|s| name.contains(s))
    {
        "player/feedback/fall_metal.ogg"
    } else if [
        "planks", "wood", "log", "oak", "spruce", "birch", "acacia", "cherry", "mangrove",
        "bamboo", "jungle", "warped", "crimson", "pale_oak",
    ]
    .iter()
    .any(|s| name.contains(s))
    {
        "player/feedback/fall_wood.ogg"
    } else {
        "player/feedback/fall_stone.ogg"
    };
    (clip, false)
}

#[allow(clippy::too_many_arguments)]
fn emit_body_impact_foley(
    cols: &ColumnStore,
    blocks: &Blocks,
    origin: DVec3,
    body: &mut solver::Body,
    landing: &mut landing::Landing,
    impact_foley_until: &mut f32,
    before: [Vec3; 5],
    dt: f32,
    id: u32,
    has_helmet: bool,
    vfx: &mut Sector0VfxPool,
    sounds: &mut MessageWriter<crate::audio::SpatialSound>,
) {
    let raw_impact = body.impact;
    let landing_hit = landing.detect(cols, blocks, origin, body, before, dt);
    let consumed_impact = body.impact.take().or(raw_impact);
    let rate = 0.94 + 0.018 * ((id % 7) as f32);

    if let Some(hit) = landing_hit {
        let base_sound = hit.emit(id, vfx);
        let is_water = base_sound.clip == "player/feedback/fall_water.ogg";
        let at = base_sound.pos;
        sounds.write(base_sound);
        *impact_foley_until = body.age + 0.85;
        if !is_water {
            let speed = consumed_impact.map_or(2.0, |(_, s)| s);
            if speed >= 1.4 {
                let scale = ((speed - 1.0) / 3.5).clamp(0.2, 1.0);
                let (gear_clip, gain) = if has_helmet && speed >= 2.2 {
                    ("player/helmet_bump.ogg", 0.22 + 0.18 * scale)
                } else {
                    ("player/prone_drop.ogg", 0.18 + 0.16 * scale)
                };
                sounds.write(crate::audio::SpatialSound {
                    npc_fall: None,
                    clip: (gear_clip).into(),
                    pos: at,
                    gain,
                    rate,
                });
            }
        }
    } else if let Some((local_pos, speed)) = consumed_impact
        && speed >= 1.4
        && body.age >= *impact_foley_until
    {
        let world_pos = origin + local_pos.as_dvec3();
        let (clip, is_water) = probe_impact_surface_clip(cols, blocks, world_pos);
        let scale = (speed / 4.0).clamp(0.28, 1.0);
        sounds.write(crate::audio::SpatialSound {
            npc_fall: None,
            clip: clip.into(),
            pos: world_pos,
            gain: 0.40 + 0.46 * scale,
            rate,
        });
        if !is_water {
            let (gear_clip, gain) = if has_helmet && speed >= 2.2 {
                ("player/helmet_bump.ogg", 0.22 + 0.18 * scale)
            } else {
                ("player/prone_drop.ogg", 0.18 + 0.16 * scale)
            };
            sounds.write(crate::audio::SpatialSound {
                npc_fall: None,
                clip: (gear_clip).into(),
                pos: world_pos,
                gain,
                rate: rate + 0.03,
            });
        }
        *impact_foley_until = body.age + 0.85;
    }
}

pub(super) fn spawn_dismemberment_gore(
    vfx: &mut Sector0VfxPool,
    decals: &mut Sector0DecalStore,
    terrain: Option<(&ColumnStore, &Blocks)>,
    origin: DVec3,
    raw_dir: Vec3,
    newly_mask: u8,
    crushed: bool,
    seed: u32,
    blood_soak: Option<&mut VehicleBloodSoakQueue>,
) {
    if (newly_mask == 0 && !crushed) || !origin.is_finite() {
        return;
    }
    let mut rng = seed.wrapping_mul(0x9e37_79b9) ^ 0x85eb_ca6b;
    let mut next_f32 = || -> f32 {
        rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        ((rng >> 8) as f32) * (1.0 / 16_777_216.0)
    };
    let dir = if raw_dir.is_finite() && raw_dir.length_squared() > 0.04 {
        raw_dir.normalize()
    } else {
        Vec3::Y
    };
    let horiz = Vec3::new(dir.x, 0.0, dir.z);
    let lateral_axis = if horiz.length_squared() > 0.01 {
        horiz.normalize()
    } else {
        Vec3::X
    };
    let forward_axis = Vec3::new(-lateral_axis.z, 0.0, lateral_axis.x);
    let head_pop = (newly_mask & 0x01) != 0;
    let obliterated = (newly_mask & 0x80) != 0;

    if crushed {
        if let Some(queue) = blood_soak {
            let hash_01 = next_f32();
            queue.0.push(VehicleBloodSoakEvent {
                crush_pos: origin,
                distance_m: 10.0 + hash_01 * 2.0,
            });
        }
        // Dark-crimson arterial mist squelched 90% outward past the outer edge of the track.
        for i in 0..10 {
            let outward = i < 9;
            let side = if outward { 1.0f32 } else { -1.0f32 };
            let lat_spd = if outward {
                2.5 + next_f32() * 2.4
            } else {
                1.0 + next_f32() * 1.1
            };
            let fwd_spd = (next_f32() - 0.5) * 1.6;
            let vel = lateral_axis * (side * lat_spd)
                + forward_axis * fwd_spd
                + Vec3::Y * (0.35 + next_f32() * 0.85);
            let edge_off = if outward { 0.34 } else { -0.16 };
            vfx.push(Particle {
                pos_world: [
                    origin.x + f64::from(lateral_axis.x * edge_off),
                    origin.y + 0.10,
                    origin.z + f64::from(lateral_axis.z * edge_off),
                ],
                vel: vel.to_array(),
                size: 0.24 + next_f32() * 0.22,
                grow_rate: 0.62,
                color_hdr: [0.34, 0.012, 0.016],
                alpha: 0.72,
                kind: ParticleKind::Smoke,
                rot_rad: next_f32() * std::f32::consts::TAU,
                gravity: 1.0,
                drag: 2.0,
                age: 0.0,
                lifetime: 0.48 + next_f32() * 0.34,
                soft_fade: 0.14,
            });
        }
        // 26 ribs/organs/tissue/bone gibs: 85% (22/26) ejected strictly outward past outer track
        // edge (2.5..6.2 m/s, low arc vy = 0.6..2.2 m/s).
        for i in 0..26 {
            let outward = i < 22;
            let side = if outward { 1.0f32 } else { -1.0f32 };
            let lat_spd = if outward {
                2.5 + next_f32() * 3.7
            } else {
                1.2 + next_f32() * 1.6
            };
            let fwd_spd = (next_f32() - 0.5) * 2.2;
            let up_spd = if outward {
                0.6 + next_f32() * 1.6
            } else {
                0.4 + next_f32() * 0.9
            };
            let vel = lateral_axis * (side * lat_spd)
                + forward_axis * fwd_spd
                + Vec3::Y * up_spd;
            let col = match i % 4 {
                0 => [0.28, 0.020, 0.024], // dark crimson organ
                1 => [0.64, 0.24, 0.26],   // pink tissue
                2 => [0.46, 0.08, 0.10],   // muscle chunk
                _ => [0.84, 0.78, 0.68],   // crushed rib/bone shard
            };
            let edge_off = if outward { 0.36 } else { -0.14 };
            vfx.push(Particle {
                pos_world: [
                    origin.x + f64::from(lateral_axis.x * edge_off),
                    origin.y + 0.08,
                    origin.z + f64::from(lateral_axis.z * edge_off),
                ],
                vel: vel.to_array(),
                size: 0.045 + next_f32() * 0.050,
                grow_rate: -0.008,
                color_hdr: col,
                alpha: 0.98,
                kind: ParticleKind::VoxelClod,
                rot_rad: next_f32() * std::f32::consts::TAU,
                gravity: 11.4,
                drag: 0.36,
                age: 0.0,
                lifetime: 0.65 + next_f32() * 0.55,
                soft_fade: 0.06,
            });
        }
        // 34 high-velocity arterial droplets: 29/34 (~85%) spraying outward past the track edge.
        for i in 0..34 {
            let outward = i < 29;
            let side = if outward { 1.0f32 } else { -1.0f32 };
            let lat_spd = if outward {
                2.5 + next_f32() * 3.7
            } else {
                1.2 + next_f32() * 1.5
            };
            let fwd_spd = (next_f32() - 0.5) * 2.4;
            let up_spd = if outward {
                0.6 + next_f32() * 1.6
            } else {
                0.35 + next_f32() * 0.85
            };
            let vel = lateral_axis * (side * lat_spd)
                + forward_axis * fwd_spd
                + Vec3::Y * up_spd;
            let edge_off = if outward { 0.32 } else { -0.14 };
            vfx.push(Particle {
                pos_world: [
                    origin.x + f64::from(lateral_axis.x * edge_off),
                    origin.y + 0.06,
                    origin.z + f64::from(lateral_axis.z * edge_off),
                ],
                vel: vel.to_array(),
                size: 0.026 + next_f32() * 0.024,
                grow_rate: -0.011,
                color_hdr: [0.30, 0.008, 0.012],
                alpha: 0.96,
                kind: ParticleKind::VoxelClod,
                rot_rad: next_f32() * std::f32::consts::TAU,
                gravity: 10.6,
                drag: 0.42,
                age: 0.0,
                lifetime: 0.45 + next_f32() * 0.40,
                soft_fade: 0.04,
            });
        }
        // If head also popped under the track, eject 9/10 skull/brain shards strictly outward.
        if head_pop {
            for i in 0..10 {
                let outward = i < 9;
                let side = if outward { 1.0f32 } else { -1.0f32 };
                let lat_spd = if outward {
                    2.8 + next_f32() * 3.4
                } else {
                    1.2 + next_f32() * 1.4
                };
                let fwd_spd = (next_f32() - 0.5) * 2.0;
                let vel = lateral_axis * (side * lat_spd)
                    + forward_axis * fwd_spd
                    + Vec3::Y * (0.7 + next_f32() * 1.5);
                let col = if i % 3 == 0 {
                    [0.88, 0.82, 0.72] // ivory skull shard
                } else {
                    [0.72, 0.43, 0.46] // brain tissue
                };
                let edge_off = if outward { 0.34 } else { -0.12 };
                vfx.push(Particle {
                    pos_world: [
                        origin.x + f64::from(lateral_axis.x * edge_off),
                        origin.y + 0.10,
                        origin.z + f64::from(lateral_axis.z * edge_off),
                    ],
                    vel: vel.to_array(),
                    size: 0.036 + next_f32() * 0.030,
                    grow_rate: -0.007,
                    color_hdr: col,
                    alpha: 0.98,
                    kind: ParticleKind::VoxelClod,
                    rot_rad: next_f32() * std::f32::consts::TAU,
                    gravity: 11.6,
                    drag: 0.36,
                    age: 0.0,
                    lifetime: 0.60 + next_f32() * 0.45,
                    soft_fade: 0.05,
                });
            }
        }
    } else if (newly_mask & 0x7F) != 0 {
        // Dramatic directional exit-cone burst for cannon/ballistic head pop or severed limb/torso.
        let ref_up = if dir.y.abs() < 0.92 { Vec3::Y } else { Vec3::X };
        let cone_right = dir.cross(ref_up).normalize_or_zero();
        let cone_up = cone_right.cross(dir).normalize_or_zero();

        // Arterial exit mist cloud bursting along the shot vector.
        for _ in 0..8 {
            let ang = next_f32() * std::f32::consts::TAU;
            let spd = 1.4 + next_f32() * 2.2;
            let spread = (cone_right * ang.cos() + cone_up * ang.sin()) * (0.25 + next_f32() * 0.75);
            let vel = dir * spd + spread + Vec3::Y * (0.10 + next_f32() * 0.45);
            vfx.push(Particle {
                pos_world: origin.to_array(),
                vel: vel.to_array(),
                size: 0.18 + next_f32() * 0.16,
                grow_rate: 0.48,
                color_hdr: [0.42, 0.016, 0.020],
                alpha: 0.68,
                kind: ParticleKind::Smoke,
                rot_rad: next_f32() * std::f32::consts::TAU,
                gravity: 1.1,
                drag: 2.2,
                age: 0.0,
                lifetime: 0.38 + next_f32() * 0.26,
                soft_fade: 0.12,
            });
        }
        // 16 flesh/brain/skull/bone chunks blasting out along the exit cone (3.2..7.5 m/s).
        for i in 0..16 {
            let ang = next_f32() * std::f32::consts::TAU;
            let spd = 3.2 + next_f32() * 4.3;
            let cone_r = (0.12 + next_f32() * 0.30) * spd;
            let vel = dir * spd
                + (cone_right * ang.cos() + cone_up * ang.sin()) * cone_r
                + Vec3::Y * (0.45 + next_f32() * 1.15);
            let col = if head_pop {
                match i % 4 {
                    0 => [0.74, 0.45, 0.48], // brain tissue
                    1 => [0.58, 0.33, 0.36], // deep brain/blood tissue
                    2 => [0.88, 0.82, 0.72], // ivory skull shard
                    _ => [0.36, 0.024, 0.028], // crimson flesh
                }
            } else {
                match i % 4 {
                    0 => [0.48, 0.08, 0.10],   // muscle chunk
                    1 => [0.64, 0.24, 0.26],   // pink tissue
                    2 => [0.86, 0.80, 0.70],   // bone splinter
                    _ => [0.32, 0.022, 0.026], // dark crimson flesh
                }
            };
            vfx.push(Particle {
                pos_world: origin.to_array(),
                vel: vel.to_array(),
                size: 0.034 + next_f32() * 0.036,
                grow_rate: -0.007,
                color_hdr: col,
                alpha: 0.98,
                kind: ParticleKind::VoxelClod,
                rot_rad: next_f32() * std::f32::consts::TAU,
                gravity: 11.4,
                drag: 0.36,
                age: 0.0,
                lifetime: 0.55 + next_f32() * 0.55,
                soft_fade: 0.06,
            });
        }
        // 28 high-speed crimson droplets shooting through the exit cone (3.2..7.5 m/s).
        for _ in 0..28 {
            let ang = next_f32() * std::f32::consts::TAU;
            let spd = 3.2 + next_f32() * 4.3;
            let cone_r = (0.10 + next_f32() * 0.34) * spd;
            let vel = dir * spd
                + (cone_right * ang.cos() + cone_up * ang.sin()) * cone_r
                + Vec3::Y * (0.30 + next_f32() * 0.95);
            vfx.push(Particle {
                pos_world: origin.to_array(),
                vel: vel.to_array(),
                size: 0.022 + next_f32() * 0.020,
                grow_rate: -0.011,
                color_hdr: [0.34, 0.009, 0.013],
                alpha: 0.96,
                kind: ParticleKind::VoxelClod,
                rot_rad: next_f32() * std::f32::consts::TAU,
                gravity: 10.4,
                drag: 0.40,
                age: 0.0,
                lifetime: 0.55 + next_f32() * 0.55,
                soft_fade: 0.04,
            });
        }
    } else if obliterated {
        // Pure full-blast obliteration scatter (0x80).
        for _ in 0..6 {
            let ang = next_f32() * std::f32::consts::TAU;
            let spd = 0.8 + next_f32() * 1.8;
            vfx.push(Particle {
                pos_world: origin.to_array(),
                vel: [ang.sin() * spd, 0.4 + next_f32() * 1.0, ang.cos() * spd],
                size: 0.24 + next_f32() * 0.20,
                grow_rate: 0.58,
                color_hdr: [0.36, 0.016, 0.020],
                alpha: 0.68,
                kind: ParticleKind::Smoke,
                rot_rad: ang,
                gravity: 1.0,
                drag: 2.2,
                age: 0.0,
                lifetime: 0.44 + next_f32() * 0.30,
                soft_fade: 0.14,
            });
        }
        for i in 0..18 {
            let ang = next_f32() * std::f32::consts::TAU;
            let radial = 1.8 + next_f32() * 3.4;
            let vel = Vec3::new(ang.sin() * radial, 1.1 + next_f32() * 2.2, ang.cos() * radial)
                + dir * 1.8;
            let col = match i % 4 {
                0 => [0.30, 0.025, 0.028],
                1 => [0.64, 0.24, 0.26],
                2 => [0.46, 0.09, 0.11],
                _ => [0.84, 0.78, 0.68],
            };
            vfx.push(Particle {
                pos_world: [origin.x, origin.y + 0.08, origin.z],
                vel: vel.to_array(),
                size: 0.045 + next_f32() * 0.045,
                grow_rate: -0.008,
                color_hdr: col,
                alpha: 0.98,
                kind: ParticleKind::VoxelClod,
                rot_rad: ang,
                gravity: 11.6,
                drag: 0.38,
                age: 0.0,
                lifetime: 0.60 + next_f32() * 0.55,
                soft_fade: 0.06,
            });
        }
        for _ in 0..24 {
            let ang = next_f32() * std::f32::consts::TAU;
            let spd = 1.4 + next_f32() * 3.2;
            vfx.push(Particle {
                pos_world: [origin.x, origin.y + 0.06, origin.z],
                vel: [ang.sin() * spd, 0.6 + next_f32() * 1.8, ang.cos() * spd],
                size: 0.024 + next_f32() * 0.020,
                grow_rate: -0.012,
                color_hdr: [0.31, 0.009, 0.013],
                alpha: 0.96,
                kind: ParticleKind::VoxelClod,
                rot_rad: ang,
                gravity: 10.6,
                drag: 0.44,
                age: 0.0,
                lifetime: 0.42 + next_f32() * 0.38,
                soft_fade: 0.04,
            });
        }
    }

    // Ground blood splatter trail & crush smear decals.
    if let Some((cols, blocks)) = terrain {
        if crushed {
            if let Some((b, top)) = surface(cols, blocks, origin)
                && !landing::wet(cols, blocks, origin.with_y(top + 0.02))
            {
                let mut pool =
                    ground_mark(origin.with_y(top), b, next_f32() * std::f32::consts::TAU);
                pool.half_extents = [0.85, 0.09, 0.78];
                pool.color = [0.20, 0.006, 0.010];
                pool.alpha = 0.96;
                decals.push(pool);
            }
            for step in [-0.48f64, 0.48f64] {
                let at = origin
                    + DVec3::new(f64::from(forward_axis.x), 0.0, f64::from(forward_axis.z)) * step;
                if let Some((b, top)) = surface(cols, blocks, at)
                    && !landing::wet(cols, blocks, at.with_y(top + 0.02))
                {
                    let yaw = forward_axis.x.atan2(forward_axis.z);
                    let mut smear = ground_mark(at.with_y(top), b, yaw);
                    smear.half_extents = [0.36, 0.07, 0.52];
                    smear.color = [0.21, 0.006, 0.010];
                    smear.alpha = 0.90;
                    decals.push(smear);
                }
            }
            for i in 0..6 {
                let side = if i < 5 { 1.0f64 } else { -1.0f64 };
                let lat = 0.55 + f64::from(next_f32()) * 1.40;
                let fwd = (f64::from(next_f32()) - 0.5) * 1.2;
                let at = origin
                    + DVec3::new(f64::from(lateral_axis.x), 0.0, f64::from(lateral_axis.z))
                        * (side * lat)
                    + DVec3::new(f64::from(forward_axis.x), 0.0, f64::from(forward_axis.z)) * fwd;
                if let Some((b, top)) = surface(cols, blocks, at)
                    && !landing::wet(cols, blocks, at.with_y(top + 0.02))
                {
                    let mut mark = ground_mark(at.with_y(top), b, next_f32() * std::f32::consts::TAU);
                    let r = 0.11 + next_f32() * 0.16;
                    mark.half_extents = [r, 0.06, r * (1.2 + next_f32() * 0.5)];
                    mark.alpha = 0.88;
                    decals.push(mark);
                }
            }
        } else {
            if ((newly_mask & 0x06) != 0 || obliterated)
                && let Some((b, top)) = surface(cols, blocks, origin)
                && !landing::wet(cols, blocks, origin.with_y(top + 0.02))
            {
                let mut pool =
                    ground_mark(origin.with_y(top), b, next_f32() * std::f32::consts::TAU);
                let r = if obliterated { 0.72 } else { 0.42 };
                pool.half_extents = [r, 0.09, r * 0.88];
                pool.alpha = 0.94;
                decals.push(pool);
            }
            // Directional ground splatter trail along the shot exit vector.
            let exit_yaw = lateral_axis.x.atan2(lateral_axis.z);
            for i in 0..8 {
                let along = 0.45 + f64::from(i as f32) * 0.28 + f64::from(next_f32()) * 0.24;
                let perp = (f64::from(next_f32()) - 0.5) * (0.35 + along * 0.35);
                let at = origin
                    + DVec3::new(f64::from(lateral_axis.x), 0.0, f64::from(lateral_axis.z)) * along
                    + DVec3::new(f64::from(forward_axis.x), 0.0, f64::from(forward_axis.z)) * perp;
                if let Some((b, top)) = surface(cols, blocks, at)
                    && !landing::wet(cols, blocks, at.with_y(top + 0.02))
                {
                    let mut mark = ground_mark(at.with_y(top), b, exit_yaw + (next_f32() - 0.5) * 0.4);
                    let r = 0.08 + next_f32() * 0.14;
                    mark.half_extents = [r, 0.06, r * (1.35 + next_f32() * 0.55)];
                    mark.alpha = 0.88;
                    decals.push(mark);
                }
            }
        }
    }
}

pub(super) enum Pool {
    Waiting,
    Spreading { pos: [f64; 3], elapsed: f32 },
    Done,
}

impl Pool {
    pub(super) fn tick(
        &mut self,
        decals: &mut Sector0DecalStore,
        id: u32,
        dt: f32,
        landing: Option<(DVec3, IVec3)>,
    ) {
        let seed = (id % 65521) as f32 * 0.351;
        match self {
            Self::Waiting => {
                if let Some((at, b)) = landing {
                    let mark = ground_mark(at, b, seed);
                    *self = Self::Spreading {
                        pos: mark.pos_world,
                        elapsed: 0.,
                    };
                    decals.push(mark);
                }
            }
            Self::Spreading { pos, elapsed } => {
                // Pruning and ring-buffer eviction can change indices. Losing
                // the original decal terminates growth permanently.
                let Some(mark) = decals.decals.iter_mut().rev().find(|d| {
                    d.kind == DecalKind::BloodDecal && d.seed == seed && d.pos_world == *pos
                }) else {
                    *self = Self::Done;
                    return;
                };
                *elapsed += dt;
                let t = (*elapsed / 1.05).min(1.);
                let r = t * (2. - t);
                mark.half_extents = [0.16 + 0.49 * r, 0.09, 0.14 + 0.41 * r];
                if t >= 1. {
                    *self = Self::Done;
                }
            }
            Self::Done => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cue() -> PlayerFallCueMsg {
        PlayerFallCueMsg {
            entity_id: 42,
            zone: BodyZone::Thorax,
            side: 0,
            u: 128,
            v: 128,
            upright: true,
        }
    }
    #[test]
    fn impact_cannot_jolt_an_armored_or_different_corpse_or_fire_twice() {
        use sector0_protocol::messages::{CorpsePostMortemUpdateMsg, NpcPosture};
        let world = Sector0ClientWorldState::default();
        let mut bodies = Bodies::default();
        let mut body = solver::start(Default::default(), false, 0., None, Vec3::ZERO);
        for _ in 0..500 {
            body.advance(0.01, |_| Some(0.));
        }
        let original = body.chest();
        bodies.list.push_back(Fallen {
            initial_variant: None,
            visible: true,
            resume: false,
            landing: landing::Landing::default(),
            cover: Cover {
                head: true,
                torso: true,
            },
            id: 45,
            owner: 7,
            seq: 1,
            last_direct: None,
            elapsed: 0.,
            origin: DVec3::ZERO,
            root_target: DVec3::ZERO,
            root_ms: 0,
            blend_left: 0.,
            skin: Skin {
                key: "skin:qa".into(),
                pixels: vec![255; 64 * 64 * 4].into(),
                slim: false,
            },
            body,
            pool: Pool::Done,
            splatter: None,
            destroyed_mask: 0,
            mutilation_mask: 0,
            crushed: false,
            head_pop_played: false,
            impact_foley_until: 0.,
            arterial_accum: 0.,
        });
        for (corpse_id, zone, seq) in [
            (44, BodyZone::RightArm, 3),
            (45, BodyZone::Head, 2),
            (45, BodyZone::Thorax, 3),
            (45, BodyZone::LeftArm, 3),
        ] {
            bodies.receive(
                &ServerMessage::PlayerImpactCue {
                    entity_id: 7,
                    corpse_id,
                    event_seq: seq,
                    zone,
                    side: 0,
                },
                &world,
            );
            bodies.receive(
                &ServerMessage::CorpsePostMortemUpdate(CorpsePostMortemUpdateMsg {
                    owner_entity_id: 7,
                    corpse_id,
                    posture: NpcPosture::DeadIntact,
                    destroyed_zones_mask: 0,
                    impulse: [1., 2., 0.],
                    event_seq: seq,
                    mutilation_mask: 0,
                    hit_zone: sector0_protocol::messages::CORPSE_HIT_ZONE_UNKNOWN,
                }),
                &world,
            );
        }
        let f = &mut bodies.list[0];
        f.body.advance(0.12, |_| Some(0.));
        assert_eq!(f.seq, 3);
        assert!(original.distance(f.body.chest()) < 0.002);
        assert!(bodies.flinch(7).is_none());
    }

    #[test]
    fn covered_zones_skip_reaction_and_uncovered_pulse_fades() {
        let cover = Cover {
            head: true,
            torso: true,
        };
        assert!(cover.protects(BodyZone::Thorax) && cover.protects(BodyZone::Head));
        assert!(!cover.protects(BodyZone::RightArm));
        let mut f = Flinch {
            zone: BodyZone::RightArm,
            side: 1,
            age: 0.065,
        };
        assert!(f.offset(6).length() > 0.03 && f.offset(9) == Vec3::ZERO);
        f.age = 0.34;
        assert_eq!(f.offset(6), Vec3::ZERO);
    }

    #[test]
    fn only_upright_fatal_torso_cues_play_a_stagger() {
        let mut c = cue();
        let mut pose = Pose::default();
        assert_eq!(reaction(None, pose, 1), None);
        for id in 1..=6 {
            assert_eq!(reaction(Some(c), pose, id), Some((id - 1) % 3));
        }
        c.zone = BodyZone::Head;
        assert_eq!(reaction(Some(c), pose, 1), None);
        c.zone = BodyZone::Stomach;
        assert!(reaction(Some(c), pose, 1).is_some());
        c.upright = false;
        assert_eq!(reaction(Some(c), pose, 1), None);
        c.upright = true;
        pose.prone = 1.;
        assert_eq!(reaction(Some(c), pose, 1), None);
    }
    #[test]
    fn pool_spreads_in_place_and_does_not_reappear_on_a_removed_block() {
        let mut decals = Sector0DecalStore::default();
        let mut pool = Pool::Waiting;
        let cell = IVec3::new(1, -61, 2);
        let at = DVec3::new(1.4, -59.81, 2.1);
        pool.tick(&mut decals, 3, 0.1, None);
        assert!(decals.decals.is_empty());
        pool.tick(&mut decals, 3, 0.1, Some((at, cell)));
        let initial = decals.decals[0].half_extents[0];
        pool.tick(&mut decals, 3, 0.5, None);
        assert_eq!(decals.decals.len(), 1);
        assert!(decals.decals[0].half_extents[0] > initial);
        decals.prune_unsupported(|_| false);
        pool.tick(&mut decals, 3, 0.5, Some((at, cell)));
        assert!(decals.decals.is_empty());
    }

    #[test]
    fn stains_do_not_leak_into_respawn_or_touch_other_skin_regions() {
        let clean = Skin {
            key: "skin:test".into(),
            pixels: vec![255; 64 * 64 * 4].into(),
            slim: false,
        };
        let mut dead = clean.clone();
        stain(&mut dead, cue());
        assert_ne!(clean.key, dead.key);
        assert!(clean.pixels.iter().all(|v| *v == 255));
        assert_ne!(dead.pixels[4 * (64 * 23 + 24)], 255);
        assert_eq!(dead.pixels[4 * (64 * 23 + 36)], 255);
    }

    #[test]
    fn tank_crush_ejects_85_percent_gibs_outward_and_queues_vehicle_blood_soak() {
        let mut vfx = Sector0VfxPool::default();
        let mut decals = Sector0DecalStore::default();
        let mut soak = VehicleBloodSoakQueue::default();
        let origin = DVec3::new(10.0, 4.0, -6.0);
        let lateral = Vec3::new(1.0, 0.0, 0.0);
        spawn_dismemberment_gore(
            &mut vfx,
            &mut decals,
            None,
            origin,
            lateral * 3.5,
            0x06,
            true,
            19,
            Some(&mut soak),
        );
        let clods: Vec<_> = vfx
            .particles
            .iter()
            .filter(|p| matches!(p.kind, ParticleKind::VoxelClod))
            .collect();
        assert_eq!(clods.len(), 60);
        let outward_clods: Vec<_> = clods.iter().filter(|p| p.vel[0] >= 2.5).collect();
        assert_eq!(
            outward_clods.len(),
            51,
            "expected exactly 85% (51/60) of crush VoxelClod gibs ejected outward >= 2.5 m/s"
        );
        assert!(outward_clods.iter().all(|p| {
            p.vel[0] <= 6.21 && p.vel[1] >= 0.59 && p.vel[1] <= 2.21 && p.pos_world[0] > origin.x
        }));
        assert_eq!(soak.0.len(), 1);
        let ev = soak.0[0];
        assert_eq!(ev.crush_pos, origin);
        assert!((10.0..=12.0).contains(&ev.distance_m));
    }

    #[test]
    fn wounded_skin_cache_reuses_arc_and_prunes_disconnected_players() {
        let world = Sector0ClientWorldState::default();
        let mut bodies = Bodies::default();
        bodies.wounds.insert(11, vec![(BodyZone::Thorax, 0, 120, 96)]);
        let base = Skin {
            key: "skin:peer11".into(),
            pixels: vec![255; 64 * 64 * 4].into(),
            slim: false,
        };
        let mut first = base.clone();
        bodies.apply_wounds(11, &world, &mut first);
        assert_ne!(first.key, base.key);
        let mut second = base.clone();
        bodies.apply_wounds(11, &world, &mut second);
        assert_eq!(first.key, second.key);
        assert!(
            Arc::ptr_eq(&first.pixels, &second.pixels),
            "repeat apply_wounds with identical wounds must reuse cached Arc<[u8]> without repainting"
        );

        // Adding another wound invalidates the cached hash and produces a distinct painted skin.
        bodies
            .wounds
            .entry(11)
            .or_default()
            .push((BodyZone::RightArm, 1, 80, 110));
        let mut third = base.clone();
        bodies.apply_wounds(11, &world, &mut third);
        assert_ne!(third.key, first.key);
        assert!(!Arc::ptr_eq(&first.pixels, &third.pixels));

        // Disconnecting / leaving view evicts both wounds and skin_cache entries.
        bodies.prune_wounds(&world, |id| id != 11);
        assert!(!bodies.wounds.contains_key(&11));
        assert!(!bodies.skin_cache.lock().unwrap().contains_key(&11));
    }

    #[test]
    fn head_pop_sound_triggers_only_for_unhelmeted_non_crushed_head_mutilation() {
        let bare = Cover {
            head: false,
            torso: false,
        };
        let helmeted = Cover {
            head: true,
            torso: false,
        };
        assert_eq!(HEAD_POP_SOUND_CLIP, "weapon/head_pop.ogg");
        assert!(is_unhelmeted_head_pop(bare, 0x01, 0, false));
        assert!(is_unhelmeted_head_pop(
            bare,
            0,
            sector0_protocol::messages::set_mutilation_stage(
                0,
                BodyZone::Head,
                sector0_protocol::messages::MUTILATION_STAGE_DESTROYED,
            ),
            false
        ));
        assert!(!is_unhelmeted_head_pop(helmeted, 0x01, 0, false));
        assert!(!is_unhelmeted_head_pop(bare, 0x01, 0, true));
        assert!(!is_unhelmeted_head_pop(bare, 0x02, 0, false));
    }
}
