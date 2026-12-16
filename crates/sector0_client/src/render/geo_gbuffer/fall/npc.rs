//! Server NPCs never enter the native player entity table. Keep a single rig
//! per NPC, including during recovery, to avoid a standing duplicate.
use super::super::{avatar, local, peer};
use super::{
    PeerDraw, Pose, Sector0ClientWorldState, Skin, landing, sample_voxel_light, solver, terrain,
};
use crate::infantry::catalog::ClientWeaponCatalog;
use crate::protocol_bridge::Sector0ServerEvent;
use crate::render::decal_pass::Sector0DecalStore;
use crate::render::vfx_pass::Sector0VfxPool;
use bevy::prelude::{MessageReader, MessageWriter, Res, ResMut, Resource, Time};
use glam::{DVec3, Vec3};
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::BlockPos;
use sector0_medical::body_pose::balance::recovery;
use sector0_protocol::messages::{
    NPC_AI_FLAG_AIMING, NPC_AI_FLAG_CROUCHING, NPC_AI_FLAG_DOWNED, NPC_AI_FLAG_LIMPING,
    NPC_AI_FLAG_SPRINTING, NPC_HELMET_VISUAL_6B47, NPC_HELMET_VISUAL_FAST, NPC_VEST_VISUAL_6B45,
    NPC_VEST_VISUAL_JPC, NPC_WEAPON_VISUAL_AK12, NPC_WEAPON_VISUAL_AWM, NPC_WEAPON_VISUAL_DEAGLE,
    NPC_WEAPON_VISUAL_GLOCK17, NPC_WEAPON_VISUAL_M4A1, NPC_WEAPON_VISUAL_SVDS, NpcPosture,
    RagdollNpcEntry,
};
use std::collections::BTreeMap;
use std::f32::consts::{PI, TAU};

#[derive(Resource, Default)]
pub(crate) struct Actors {
    live: BTreeMap<u32, Actor>,
    skin: Option<Skin>,
    dimension: String,
}

struct Actor {
    msg: RagdollNpcEntry,
    pos: DVec3,
    yaw: f32,
    visible: bool,
    pose: Pose,
    feet: peer::Footwork,
    fall: Option<Fall>,
    generation: u32,
    wounds: Vec<(sector0_protocol::messages::BodyZone, u8, u8, u8)>,
    stained_skin: Option<Skin>,
    prev_destroyed_mask: u8,
    prev_crushed: bool,
    pool: super::Pool,
}

struct Fall {
    body: solver::Body,
    landing: landing::Landing,
    downed: bool,
    next_reaction: u8,
    generation: u16,
    variant: Option<usize>,
    reactions: u8,
    voices: u8,
    late: bool,
    followup_hits: u8,
    recovering: Option<avatar::Palette>,
    rise: f32,
}

impl Fall {
    fn react(&mut self, id: u32, origin: DVec3) -> Option<crate::audio::FallSound> {
        if !self.downed {
            return None;
        }
        let (base, strength) = match self.next_reaction {
            0 => (2.0, 1.),
            1 => (4.1, 0.70),
            2 => (6.6, 0.38),
            _ => return None,
        };
        let seed = (id.wrapping_mul(0x9e37_79b9)
            ^ u32::from(self.generation).wrapping_mul(0x85eb_ca6b))
        .rotate_right(u32::from(self.next_reaction) * 9);
        let at = base + (seed % 79) as f32 * 0.01;
        if self.body.age < at {
            return None;
        }
        self.next_reaction += 1;
        if seed.is_multiple_of(5) {
            return None;
        }
        self.reactions += 1;
        self.body.brace(seed & 1 == 0, strength);
        if self.generation == 0 || (seed >> 8) % 10 >= 8 - u32::from(self.next_reaction) * 2 {
            return None;
        }
        let clip = match (seed >> 16) % 5 {
            0 => "player/voice/exertion_breath_1.ogg",
            1 => "player/voice/exertion_breath_2.ogg",
            2 => "player/voice/exertion_breath_3.ogg",
            3 => "player/voice/exertion_breath_4.ogg",
            _ => "player/voice/exertion_breath_5.ogg",
        };
        Some(crate::audio::FallSound {
            clip,
            pos: origin + self.body.chest().as_dvec3(),
            gain: 0.66 * strength,
            rate: 0.94 + 0.06 * f32::from(self.next_reaction),
            npc_fall: Some((id, self.generation)),
        })
    }
}

fn uniform() -> Option<Skin> {
    let bytes = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../client/src/main/resources/assets/sector0/textures/entity/npc_soldier_military.png"
    ));
    let image = image::load_from_memory(bytes).ok()?.into_rgba8();
    (image.dimensions() == (64, 64)).then(|| Skin {
        slim: false,
        key: "skin:sector0:npc_soldier_military".into(),
        pixels: image.into_raw().into(),
    })
}

fn display_keys(e: &RagdollNpcEntry) -> ([String; 3], &'static str) {
    let helmet = match e.helmet_visual_id {
        NPC_HELMET_VISUAL_6B47 => "gear:helmet_6b47",
        NPC_HELMET_VISUAL_FAST => "gear:helmet_opscore_fast",
        _ => "",
    };
    let vest = match e.vest_visual_id {
        NPC_VEST_VISUAL_6B45 => "gear:vest_6b45",
        NPC_VEST_VISUAL_JPC => "gear:vest_jpc_avs",
        _ => "",
    };
    let held = match e.weapon_visual_id {
        NPC_WEAPON_VISUAL_AK12 => "ak12_2023",
        NPC_WEAPON_VISUAL_M4A1 => "m4a1_block2",
        NPC_WEAPON_VISUAL_AWM => "awm_338",
        NPC_WEAPON_VISUAL_SVDS => "svds",
        NPC_WEAPON_VISUAL_GLOCK17 => "glock17",
        NPC_WEAPON_VISUAL_DEAGLE => "deagle_50",
        _ => "",
    };
    ([helmet.into(), vest.into(), String::new()], held)
}

fn is_dead(e: &RagdollNpcEntry) -> bool {
    matches!(
        e.posture,
        NpcPosture::DeadIntact | NpcPosture::DeadCrushed | NpcPosture::DeadTornOpen
    )
}

impl Actor {
    fn new(msg: RagdollNpcEntry) -> Self {
        // Fresh 1-tick cannon kill or instant track crush starts with cleared prev_* so
        // step() always emits the initial gore burst; late observers (age_ms >= 600) skip replay.
        let fresh_spawn = msg.fall.is_none_or(|f| f.age_ms < 600);
        let prev_destroyed_mask = if fresh_spawn {
            0
        } else {
            msg.destroyed_zones_mask
        };
        let prev_crushed = if fresh_spawn {
            false
        } else {
            msg.posture == NpcPosture::DeadCrushed
        };
        Self {
            pos: DVec3::from_array(msg.pos),
            yaw: PI + msg.yaw_rad,
            msg,
            pose: Pose::default(),
            visible: false,
            feet: Default::default(),
            fall: None,
            generation: 0,
            wounds: Vec::new(),
            stained_skin: None,
            prev_destroyed_mask,
            prev_crushed,
            pool: super::Pool::Waiting,
        }
    }
    fn update(&mut self, e: RagdollNpcEntry, dt: f32, visible: bool) {
        let target = DVec3::from_array(e.pos);
        let last = self.msg;
        let interrupted = if (is_dead(&e) || e.posture == NpcPosture::KnockedDown)
            && self.fall.as_ref().is_some_and(|f| f.recovering.is_some())
        {
            self.palette()
        } else {
            None
        };
        self.msg = e;
        let old = self.pos;
        let jump = !self.visible || old.distance_squared(target) > 16.;
        self.visible = visible;
        let t = if jump { 1. } else { 1. - (-dt * 21.).exp() };
        self.pos = old.lerp(target, f64::from(t));
        // Server heading is atan2(dx, dz). The skin faces local -Z.
        let dy = (e.yaw_rad - self.yaw).rem_euclid(TAU) - PI;
        self.yaw = (self.yaw + dy * t).rem_euclid(TAU);
        if !visible {
            if e.posture != last.posture || e.event_seq != last.event_seq {
                self.fall = None;
            }
            return;
        }
        if jump && e.anim_progress >= 0.6 && self.fall.as_ref().is_some_and(|f| !f.body.settled()) {
            self.fall = None;
        }
        if is_dead(&e) || matches!(e.posture, NpcPosture::KnockedDown | NpcPosture::GettingUp) {
            self.pos.y = super::follow_height(self.pos.y, target.y);
            let downed =
                e.posture == NpcPosture::KnockedDown && e.ai_flags & NPC_AI_FLAG_DOWNED != 0;
            let raw_impulse = Vec3::from_array(e.impulse);
            let impulse = raw_impulse.clamp_length_max(8.5);
            let f = self.fall.get_or_insert_with(|| {
                let late = jump
                    && (e.anim_progress > 0.6
                        || e.posture == NpcPosture::GettingUp
                        || e.fall.is_some_and(|f| f.age_ms > 150));
                let pattern = match e.fall {
                    Some(f) if e.posture != NpcPosture::DeadCrushed => f.stagger.map(u32::from),
                    Some(_) => None,
                    None => ((downed || (is_dead(&e) && e.posture != NpcPosture::DeadCrushed))
                        && raw_impulse.length() < 4.5)
                        .then_some(e.npc_id.wrapping_add(self.generation) % 3),
                };
                // Reconstruct a normal fall before the first draw. Starting every
                // late arrival prone mirrored the torso for two of the variants.
                let mut p = if late { Pose::default() } else { self.pose };
                if (late && pattern.is_none()) || e.posture == NpcPosture::DeadCrushed {
                    p.prone = 1.;
                }
                let mut body = solver::start(p, false, self.yaw, pattern, impulse);
                body.follow_server_root(late && pattern.is_none());
                Fall {
                    generation: e.fall.map_or(0, |f| f.generation),
                    variant: body.variant(),
                    reactions: 0,
                    voices: 0,
                    body,
                    downed,
                    next_reaction: 0,
                    late,
                    followup_hits: 0,
                    landing: Default::default(),
                    recovering: None,
                    rise: 0.,
                }
            });
            if !jump && f.recovering.is_none() {
                f.body.carry_root((self.pos - old).as_vec3());
            }
            if e.posture == NpcPosture::GettingUp {
                f.recovering.get_or_insert_with(|| f.body.palette());
                f.rise = e.anim_progress.clamp(0., 1.);
            } else {
                if let Some(palette) = interrupted {
                    f.body.resume_at(&palette);
                    f.body.kick(impulse.clamp_length_max(0.65));
                }
                f.recovering = None;
                f.rise = 0.;
                if (is_dead(&last) || last.posture == NpcPosture::KnockedDown)
                    && e.fall.map(|f| f.generation) == last.fall.map(|f| f.generation)
                    && e.event_seq != last.event_seq
                    && raw_impulse.length_squared() > 0.0001
                    && (last.impulse != e.impulse
                        || (last.posture == e.posture && downed == f.downed))
                {
                    f.followup_hits = f.followup_hits.saturating_add(1);
                    let local_dir = glam::Quat::from_rotation_y(-self.yaw) * raw_impulse.with_y(0.);
                    let side = if local_dir.z.abs() >= local_dir.x.abs() {
                        u8::from(local_dir.z < 0.)
                    } else if local_dir.x < 0. {
                        2
                    } else {
                        3
                    };
                    if raw_impulse.length() >= 4.5 && e.posture != NpcPosture::DeadCrushed {
                        f.body.kick_blast(impulse);
                    } else if e.posture != NpcPosture::DeadCrushed {
                        // First light hit during stagger visibly jolts the runner; headshot, heavy
                        // shot, or 2nd+ finishing shot drops them straight into directional ragdoll.
                        // Settled corpses visibly snap and rock on every follow-up shot.
                        let interrupt = raw_impulse.length() >= 2.85 || f.followup_hits >= 2;
                        f.body.hit_jolt(
                            raw_impulse.clamp_length_max(3.4),
                            sector0_medical::BodyZone::Thorax,
                            side,
                            interrupt,
                        );
                    }
                }
                if jump
                    && e.fall
                        .is_some_and(|s| f32::from(s.age_ms) * 0.001 > f.body.age + 0.15)
                {
                    f.late = true;
                }
                if is_dead(&e) && f.downed && f.body.variant().is_none() {
                    f.body.release();
                }
            }
            f.downed = downed;
            return;
        }
        // A medical revive can jump straight to Standing with no GettingUp sample.
        if !jump
            && let Some(f) = &mut self.fall
            && f.rise < 1.
        {
            f.downed = false;
            f.recovering.get_or_insert_with(|| f.body.palette());
            f.rise = (f.rise + dt / 0.64).min(1.);
            if f.rise < 1. {
                return;
            }
        }
        if self.fall.take().is_some() || jump {
            self.feet = Default::default();
            self.pose = Pose::default();
        }
        let speed = if jump {
            0.
        } else {
            ((self.pos - old).as_vec3().with_y(0.).length() / dt.max(1e-4)).min(7.)
        };
        let p = &mut self.pose;
        let flag = |bit| f32::from(e.ai_flags & bit != 0);
        peer::approach(&mut p.ads, flag(NPC_AI_FLAG_AIMING), dt, 16.);
        peer::approach(&mut p.sprint, flag(NPC_AI_FLAG_SPRINTING), dt, 12.);
        peer::approach(&mut p.crouch, flag(NPC_AI_FLAG_CROUCHING), dt, 14.);
        peer::approach(&mut p.moving, (speed / 3.6).min(1.), dt, 14.);
        let lean = if e.posture == NpcPosture::Leaning {
            0.38 * (PI * e.anim_progress.clamp(0., 1.)).sin()
        } else {
            0.
        };
        peer::approach(
            &mut p.pitch,
            -lean - 0.09 * flag(NPC_AI_FLAG_LIMPING),
            dt,
            14.,
        );
        self.feet.update(p, self.pos, self.yaw, speed, dt);
    }

    fn palette(&self) -> Option<Box<avatar::Palette>> {
        let f = self.fall.as_ref()?;
        let Some(from) = f.recovering else {
            return Some(Box::new(f.body.palette()));
        };
        Some(recovery(from, f.rise, self.yaw, false))
    }

    fn take_gore_event(&mut self) -> Option<(DVec3, Vec3, u8, bool, u32)> {
        let mask = self.msg.destroyed_zones_mask;
        let crushed = self.msg.posture == NpcPosture::DeadCrushed;
        let newly_mask = mask & !self.prev_destroyed_mask;
        let newly_crushed = crushed && !self.prev_crushed;
        self.prev_destroyed_mask = mask;
        self.prev_crushed = crushed;
        if newly_mask == 0 && !newly_crushed {
            return None;
        }
        let pal = self.palette();
        let gore_origin =
            super::gore_origin_for_mask(self.pos, pal.as_deref(), newly_mask, crushed);
        let raw_impulse = Vec3::from_array(self.msg.impulse);
        let dir = if raw_impulse.is_finite() {
            raw_impulse
        } else {
            Vec3::ZERO
        };
        Some((
            gore_origin,
            dir,
            newly_mask,
            crushed,
            self.msg.npc_id ^ u32::from(self.msg.event_seq),
        ))
    }
}

impl Actors {
    fn sync(&mut self, world: &Sector0ClientWorldState, dt: f32, visible: impl Fn(DVec3) -> bool) {
        if self.dimension != world.npc_dimension {
            self.dimension.clone_from(&world.npc_dimension);
            self.live.clear();
        }
        self.live
            .retain(|id, _| world.ragdoll_npcs.contains_key(id));
        if !world.ragdoll_npcs.is_empty() && self.skin.is_none() {
            self.skin = uniform();
        }
        for (&id, &e) in &world.ragdoll_npcs {
            let draw = e.destroyed_zones_mask & 128 == 0 && visible(DVec3::from_array(e.pos));
            let actor = self.live.entry(id).or_insert_with(|| Actor::new(e));
            let generation = e.fall.map_or_else(
                || world.npc_falls.get(&id).copied().unwrap_or_default(),
                |f| u32::from(f.generation),
            );
            if actor.generation != generation {
                if actor.fall.as_ref().is_some_and(|f| f.recovering.is_none()) {
                    actor.fall = None;
                }
                actor.generation = generation;
            }
            actor.update(e, dt, draw);
        }
    }

    pub(in crate::render::geo_gbuffer) fn extract(
        &self,
        columns: Option<&ColumnStore>,
        catalog: Option<&ClientWeaponCatalog>,
        out: &mut Vec<PeerDraw>,
    ) {
        let Some(skin) = &self.skin else {
            return;
        };
        for (&id, a) in &self.live {
            if !a.visible {
                continue;
            }
            let (block, sky) = sample_voxel_light(columns, a.pos.to_array());
            let (gear, held) = display_keys(&a.msg);
            let held = if a.fall.is_some() { "" } else { held };
            let length = catalog
                .and_then(|c| c.render_spec(held))
                .map_or(1., |spec| spec.length_m);
            let destroyed_mask = a.msg.destroyed_zones_mask & 0x7F;
            let crushed = a.msg.posture == NpcPosture::DeadCrushed;
            let mut draw_skin = a.stained_skin.as_ref().unwrap_or(skin).clone();
            if destroyed_mask != 0 {
                draw_skin.key.push_str(&format!(":d{destroyed_mask:02x}"));
            }
            if crushed {
                draw_skin.key.push_str(":c");
            }
            out.push(PeerDraw {
                local: Some(Box::new(local::Appearance {
                    gear,
                    view: local::View::World,
                })),
                flinch: None,
                fallen: a.palette(),
                skin: draw_skin,
                pose: a.pose,
                // The renderer masks ids to 24 bits. Keep ordinary NPC and
                // player shadows distinct even if their server ids match.
                entity: 0x0080_0000 | (id & 0x007f_ffff),
                pos: a.pos.to_array(),
                yaw: if a.fall.is_some() { 0. } else { a.yaw },
                weapon: if held.is_empty() {
                    String::new()
                } else {
                    format!("weapon:{held}")
                },
                attachments: Default::default(),
                light: [block, sky],
                length,
                destroyed_mask,
                crushed,
            });
        }
    }

    pub(crate) fn report(&self) -> Vec<serde_json::Value> {
        self.live
            .iter()
            .map(|(id, a)| {
                serde_json::json!({
                    "id":id,"pos":a.pos.to_array(),"server_pos":a.msg.pos,
                    "seq":a.msg.event_seq,"posture":a.msg.posture as u8,
                    "generation":a.msg.fall.map(|f| f.generation),
                    "server_ms":a.msg.fall.map(|f| f.age_ms),
                    "variant":a.fall.as_ref().and_then(|f|f.variant),
                    "reactions":a.fall.as_ref().map(|f|f.reactions),
                    "voices":a.fall.as_ref().map(|f|f.voices),
                    "joints":a.fall.as_ref().map(|f|f.body.joints().map(|p| (a.pos+p.as_dvec3()).to_array())),
                    "draw":a.visible && self.skin.is_some(),
                    "age":a.fall.as_ref().map(|f| f.body.age),
                    "chest":a.palette().map(|p| (a.pos+p[4].w_axis.truncate().lerp(p[2].w_axis.truncate(),0.61).as_dvec3()).to_array()),
                    "settled":a.fall.as_ref().is_some_and(|f|f.body.settled()),
                    "downed":a.fall.as_ref().is_some_and(|f|f.downed)
                })
            })
            .collect()
    }
}

pub(in crate::render::geo_gbuffer) fn step(
    time: Res<Time>,
    mut actors: ResMut<Actors>,
    mut server_events: MessageReader<Sector0ServerEvent>,
    world: Res<Sector0ClientWorldState>,
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    mut decals: ResMut<Sector0DecalStore>,
    mut vfx: ResMut<Sector0VfxPool>,
    mut sounds: MessageWriter<crate::audio::FallSound>,
) {
    let dt = time.delta_secs();
    let terrain = columns.as_deref().zip(blocks.as_deref());
    actors.sync(&world, dt, |pos| {
        terrain.is_some_and(|(cols, _)| {
            let p = pos.floor().as_ivec3();
            cols.block(BlockPos::new(p.x, p.y, p.z)).is_ok()
        })
    });
    // Record pixel blood/wound marks onto struck NPCs (living & dead ragdolls) on flesh impacts.
    if let Some(base_skin) = actors.skin.clone() {
        use sector0_protocol::messages::{BodyZone, ServerMessage};
        for ev in server_events.read() {
            let ServerMessage::WeaponBulletImpact(imp) = &ev.message else {
                continue;
            };
            if imp.material_class != 8 || !imp.pos.iter().all(|v| v.is_finite()) {
                continue;
            }
            let hit = DVec3::from_array(imp.pos);
            let best = actors
                .live
                .iter_mut()
                .filter_map(|(_, a)| {
                    let dx = hit.x - a.pos.x;
                    let dz = hit.z - a.pos.z;
                    let dy = hit.y - a.pos.y;
                    let h2 = dx * dx + dz * dz;
                    let max_r = if a.fall.is_some() { 1.35 } else { 0.85 };
                    (h2 <= max_r * max_r && (-0.25..=2.05).contains(&dy)).then_some((a, h2, dy))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((actor, _, dy)) = best {
                let local = glam::Quat::from_rotation_y(-actor.yaw)
                    * (hit - actor.pos).as_vec3();
                let zone = if dy >= 1.42 {
                    BodyZone::Head
                } else if dy >= 0.72 {
                    if local.x > 0.22 {
                        BodyZone::RightArm
                    } else if local.x < -0.22 {
                        BodyZone::LeftArm
                    } else if dy >= 1.06 {
                        BodyZone::Thorax
                    } else {
                        BodyZone::Stomach
                    }
                } else if local.x >= 0.0 {
                    BodyZone::RightLeg
                } else {
                    BodyZone::LeftLeg
                };
                let side = if local.z.abs() >= local.x.abs() {
                    u8::from(local.z > 0.0)
                } else if local.x > 0.0 {
                    2
                } else {
                    3
                };
                let hash = (imp.pos[0].to_bits() as u32) ^ (imp.pos[1].to_bits() as u32).rotate_left(5);
                let u = 48u8.saturating_add((hash % 160) as u8);
                let v = 40u8.saturating_add(((hash >> 8) % 168) as u8);
                if actor.wounds.len() < 16 {
                    actor.wounds.push((zone, side, u, v));
                    let skin = actor.stained_skin.get_or_insert_with(|| base_skin.clone());
                    super::paint_wound_mark(skin, zone, side, u, v);
                }
                // Trigger localized zone twitch on dying/fallen NPCs matching exact hit location.
                if let Some(f) = actor.fall.as_mut() {
                    let med_zone = match zone {
                        BodyZone::Head => sector0_medical::BodyZone::Head,
                        BodyZone::Thorax => sector0_medical::BodyZone::Thorax,
                        BodyZone::Stomach => sector0_medical::BodyZone::Stomach,
                        BodyZone::LeftArm => sector0_medical::BodyZone::LeftArm,
                        BodyZone::RightArm => sector0_medical::BodyZone::RightArm,
                        BodyZone::LeftLeg => sector0_medical::BodyZone::LeftLeg,
                        BodyZone::RightLeg => sector0_medical::BodyZone::RightLeg,
                    };
                    f.body.twitch(med_zone, side);
                }
            }
        }
    } else {
        for _ in server_events.read() {}
    }
    let Some((cols, blocks)) = terrain else {
        return;
    };
    let mut solids = Vec::new();
    for (&id, a) in &mut actors.live {
        if let Some((gore_origin, dir, newly_mask, crushed, seed)) = a.take_gore_event() {
            super::spawn_dismemberment_gore(
                &mut vfx,
                &mut decals,
                terrain,
                gore_origin,
                dir,
                newly_mask,
                crushed,
                seed,
            );
        }
        if !is_dead(&a.msg) {
            a.pool = super::Pool::Waiting;
        }
        let Some(f) = &mut a.fall else {
            continue;
        };
        if !a.visible || f.recovering.is_some() {
            continue;
        }
        if f.late {
            // Recover only elapsed motion, including past gestures, silently.
            // A heartbeat carries age even after anim_progress has stopped.
            let elapsed = a.msg.fall.map_or(2.5, |m| f32::from(m.age_ms) * 0.001);
            let mut remaining = (elapsed.min(10.) - f.body.age).max(0.);
            while remaining > 0.001 {
                let step = remaining.min(0.05);
                solids.clear();
                terrain::collect(cols, blocks, a.pos, f.body.bounds(step), &mut solids);
                let _ = f.react(id, a.pos);
                f.body.advance_on(step, &solids);
                remaining -= step;
                if f.body.settled() && (!f.downed || f.next_reaction >= 3) {
                    break;
                }
            }
            f.body.impact = None;
            f.late = false;
            if a.msg.fall.is_none() {
                f.next_reaction = 3;
            }
        }
        solids.clear();
        terrain::collect(cols, blocks, a.pos, f.body.bounds(dt), &mut solids);
        let before = f.body.landing_points();
        if let Some(s) = f.react(id, a.pos) {
            sounds.write(s);
            f.voices += 1;
        }
        f.body.advance_on(dt, &solids);
        if let Some(hit) = f
            .landing
            .detect(cols, blocks, a.pos, &mut f.body, before, dt)
        {
            sounds.write(hit.emit(id, &mut vfx));
        }
        if is_dead(&a.msg) {
            let mut landing_pool = None;
            if matches!(a.pool, super::Pool::Waiting) && (f.body.settled() || f.body.age > 1.8) {
                let at = a.pos + f.body.chest().as_dvec3();
                if let Some((b, top)) = terrain::surface(cols, blocks, at)
                    && (at.y - top).abs() < 0.48
                    && !landing::wet(cols, blocks, at.with_y(top + 0.02))
                {
                    landing_pool = Some((at.with_y(top), b));
                }
            }
            a.pool.tick(&mut decals, id ^ 0x4000_0000, dt, landing_pool);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sector0_protocol::messages::{RagdollNpcBatchMsg, ServerMessage};

    fn entry(seq: u16, posture: NpcPosture) -> RagdollNpcEntry {
        RagdollNpcEntry {
            fall: None,
            npc_id: 7,
            pos: [1., 2., 3.],
            vel: [0.; 3],
            yaw_rad: 0.,
            posture,
            lean_dir_rad: 0.,
            anim_progress: 0.,
            destroyed_zones_mask: 0,
            impulse: [0.; 3],
            event_seq: seq,
            helmet_visual_id: 0,
            vest_visual_id: 0,
            weapon_visual_id: 0,
            ai_flags: 0,
        }
    }

    fn send(w: &mut Sector0ClientWorldState, e: RagdollNpcEntry) {
        w.apply_server_message(&ServerMessage::RagdollNpcBatch(RagdollNpcBatchMsg {
            npcs: vec![e],
        }));
    }

    #[test]
    fn repeated_fall_uses_shared_variant_without_resetting_contacts() {
        let mut world = Sector0ClientWorldState::default();
        let mut actors = Actors::default();
        let mut e = entry(53, NpcPosture::KnockedDown);
        e.ai_flags = NPC_AI_FLAG_DOWNED;
        e.fall = Some(sector0_protocol::messages::NpcFall {
            generation: 7,
            age_ms: 0,
            stagger: Some(1),
        });
        send(&mut world, e);
        actors.sync(&world, 0.01, |_| true);
        let f = actors.live.get_mut(&7).unwrap().fall.as_mut().unwrap();
        assert_eq!(f.body.variant(), Some(1));
        f.next_reaction = 2;
        for _ in 0..30 {
            f.body.advance_on(
                0.1,
                &[terrain::Solid::new(Vec3::splat(-5.), Vec3::new(5., 0., 5.))],
            );
        }
        let joints = f.body.joints();
        let age = f.body.age;
        e.event_seq += 1;
        e.impulse = [0.1, 0., 0.];
        e.fall.as_mut().unwrap().age_ms = 3000;
        send(&mut world, e);
        actors.sync(&world, 0.01, |_| true);
        let f = actors.live[&7].fall.as_ref().unwrap();
        assert_eq!(f.body.age, age);
        assert_eq!(f.body.joints(), joints);
        assert_eq!(f.next_reaction, 2);
        let mut joined = Actors::default();
        joined.sync(&world, 0.01, |_| true);
        let copy = joined.live[&7].fall.as_ref().unwrap();
        assert_eq!(copy.body.variant(), Some(1));
        assert!(copy.late);
        e.event_seq += 2;
        e.fall = Some(sector0_protocol::messages::NpcFall {
            generation: 8,
            age_ms: 0,
            stagger: Some(2),
        });
        send(&mut world, e);
        actors.sync(&world, 0.01, |_| true);
        let next = actors.live[&7].fall.as_ref().unwrap();
        assert_eq!(next.body.variant(), Some(2));
        assert_eq!(next.body.age, 0.);
    }

    #[test]
    fn reactions_are_finite_fade_and_do_not_repeat_on_death() {
        let mut silent = false;
        let mut voiced = false;
        for generation in 1..=64 {
            let mut e = entry(3, NpcPosture::KnockedDown);
            e.ai_flags = NPC_AI_FLAG_DOWNED;
            e.fall = Some(sector0_protocol::messages::NpcFall {
                generation,
                age_ms: 0,
                stagger: Some(0),
            });
            let mut a = Actor::new(e);
            a.update(e, 0.01, true);
            let f = a.fall.as_mut().unwrap();
            let mut count = 0;
            let mut prev_t = 0.;
            let mut gain = 1.;
            for t in 0..1000 {
                f.body.age = t as f32 * 0.01;
                if let Some(s) = f.react(e.npc_id, a.pos) {
                    assert!(s.gain < gain && f.body.age - prev_t > 1.2 && f.body.age < 8.);
                    assert_eq!(s.npc_fall, Some((7, generation)));
                    gain = s.gain;
                    prev_t = f.body.age;
                    count += 1;
                }
            }
            assert!(count <= 3 && f.next_reaction == 3);
            silent |= count == 0;
            voiced |= count > 0;
            f.next_reaction = 0;
            f.body.age = 2.8;
            e.posture = NpcPosture::DeadIntact;
            e.ai_flags = 0;
            e.event_seq += 1;
            a.update(e, 0.01, true);
            assert!(a.fall.as_mut().unwrap().react(7, a.pos).is_none());
        }
        assert!(silent && voiced);
    }

    #[test]
    fn moving_root_stays_close_during_a_two_tick_drop() {
        let start = entry(4, NpcPosture::KnockedDown);
        let mut a = Actor::new(start);
        a.update(start, 0.01, true);
        let mut next = start;
        next.pos[1] -= 0.74;
        a.update(next, 0.01, true);
        assert!((0.0..=0.32).contains(&(a.pos.y - next.pos[1])));
        let y = a.pos.y;
        a.update(next, 0.01, true);
        assert!(a.pos.y < y && a.pos.y >= next.pos[1]);
    }

    #[test]
    fn late_observer_recovers_the_same_resting_npc_on_flat_ground() {
        let floor = terrain::Solid::new(Vec3::new(-8., -1., -8.), Vec3::new(8., 0., 8.));
        for id in 6..9 {
            let standing = RagdollNpcEntry {
                npc_id: id,
                ..entry(1, NpcPosture::Standing)
            };
            let mut first = Actor::new(standing);
            first.update(standing, 0.01, true);
            let down = RagdollNpcEntry {
                npc_id: id,
                ai_flags: NPC_AI_FLAG_DOWNED,
                ..entry(2, NpcPosture::KnockedDown)
            };
            first.generation = 1;
            first.update(down, 0.01, true);
            let old = RagdollNpcEntry {
                anim_progress: 1.,
                ..down
            };
            let mut joined = Actor::new(old);
            joined.generation = 1;
            joined.update(old, 0.01, true);
            let settle = |mut a: Actor| {
                let fall = a.fall.as_mut().unwrap();
                for _ in 0..30 {
                    fall.body.advance_on(0.1, std::slice::from_ref(&floor));
                }
                fall.body.chest()
            };
            let delta = settle(first).distance(settle(joined));
            assert!(delta < 0.04, "NPC {id} changed position by {delta}");
        }
    }

    #[test]
    fn old_pose_cannot_revive_a_fallen_npc_or_undo_despawn() {
        let mut world = Sector0ClientWorldState::default();
        let walking = entry(u16::MAX, NpcPosture::Standing);
        let down = entry(0, NpcPosture::KnockedDown);
        send(&mut world, walking);
        send(&mut world, down);
        send(&mut world, walking);
        assert_eq!(world.ragdoll_npcs.get(&7), Some(&down));
        let shift = RagdollNpcEntry {
            pos: [2., 2., 3.],
            ..down
        };
        send(&mut world, shift);
        assert_eq!(world.ragdoll_npcs.get(&7), Some(&shift));
        world.apply_server_message(&ServerMessage::RagdollNpcDespawn(7));
        send(&mut world, down);
        assert!(world.ragdoll_npcs.is_empty());
        let mut joined = Sector0ClientWorldState::default();
        send(&mut joined, walking);
        assert_eq!(joined.ragdoll_npcs.get(&7), Some(&walking));
    }

    #[test]
    fn one_draw_per_npc_with_continuous_pose_and_distinct_shadow_id() {
        let mut actors = Actors::default();
        let walking = entry(1, NpcPosture::Standing);
        let mut down = entry(2, NpcPosture::KnockedDown);
        down.ai_flags = NPC_AI_FLAG_DOWNED;
        let dead = entry(3, NpcPosture::DeadIntact);
        let mut w = Sector0ClientWorldState::default();
        for (i, e) in [walking, down, down, dead, dead].into_iter().enumerate() {
            send(&mut w, e);
            actors.sync(&w, 0.016, |_| true);
            let mut out = Vec::new();
            actors.extract(None, None, &mut out);
            assert_eq!(out.len(), 1);
            assert_ne!(out[0].entity & 0x00ff_ffff, e.npc_id);
            assert_eq!(out[0].fallen.is_some(), i > 0);
            assert_eq!(out[0].skin.pixels.len(), 16384);
            let a = actors.live.get_mut(&7).unwrap();
            if i > 0 {
                let b = a.fall.as_mut().unwrap();
                assert!((b.body.age - (i - 1) as f32 * 0.1).abs() < 0.001);
                assert_eq!(b.downed, i < 3);
                b.body.advance(0.1, |_| Some(0.));
            }
        }
        actors.sync(&w, 0.016, |_| false);
        let mut hidden = Vec::new();
        actors.extract(None, None, &mut hidden);
        assert!(hidden.is_empty());
        actors.sync(&w, 0.016, |_| true);
        actors.extract(None, None, &mut hidden);
        assert_eq!(hidden.len(), 1);
        assert!(actors.live[&7].fall.as_ref().unwrap().body.age > 0.39);
        w.apply_server_message(&ServerMessage::RagdollNpcDespawn(7));
        actors.sync(&w, 0.016, |_| true);
        assert!(actors.live.is_empty());
    }

    #[test]
    fn recovery_blends_the_last_body_into_a_single_standing_pose() {
        let mut actors = Actors::default();
        let mut w = Sector0ClientWorldState::default();
        send(&mut w, entry(1, NpcPosture::KnockedDown));
        actors.sync(&w, 0.02, |_| true);
        let b = &mut actors.live.get_mut(&7).unwrap().fall.as_mut().unwrap().body;
        for _ in 0..15 {
            b.advance(0.1, |_| Some(0.));
        }
        let start = b.palette();
        for f in [0., 0.1, 0.25, 0.4, 0.57, 0.74, 0.91, 1.] {
            send(
                &mut w,
                RagdollNpcEntry {
                    anim_progress: f,
                    ..entry(2, NpcPosture::GettingUp)
                },
            );
            actors.sync(&w, 0.02, |_| true);
            let mut out = Vec::new();
            actors.extract(None, None, &mut out);
            let p = out[0].fallen.as_ref().unwrap();
            if f == 0. {
                assert!((p[2].w_axis - start[2].w_axis).length() < 1e-4);
            }
            if f == 1. {
                assert!(p[2].w_axis.y > 1.3);
            }
            assert!(p.iter().all(|m| (m.determinant() - 1.).abs() < 1e-3));
            if f > 0. && f < 1. {
                for (u, v, target) in [
                    (0, 1, 0.5),
                    (2, 4, 0.75),
                    (5, 6, 0.375),
                    (6, 7, 0.375),
                    (8, 9, 0.375),
                    (9, 10, 0.375),
                    (11, 12, 0.375),
                    (12, 13, 0.375),
                    (14, 15, 0.375),
                    (15, 16, 0.375),
                ] {
                    let actual = (p[u].w_axis - p[v].w_axis).length();
                    assert!(
                        (actual - target).abs() < 0.035,
                        "joints {u}-{v} at {f}: {actual}"
                    );
                }
            }
        }
        send(&mut w, entry(3, NpcPosture::Standing));
        actors.sync(&w, 0.02, |_| true);
        assert!(actors.live[&7].fall.is_none());
    }
    #[test]
    fn offscreen_death_and_a_full_life_between_frames_do_not_replay_an_old_fall() {
        let mut a = Actors::default();
        let mut w = Sector0ClientWorldState::default();
        send(&mut w, entry(1, NpcPosture::Standing));
        a.sync(&w, 0.01, |_| true);
        send(&mut w, entry(2, NpcPosture::KnockedDown));
        a.sync(&w, 0.01, |_| true);
        a.sync(&w, 0.01, |_| false);
        send(
            &mut w,
            RagdollNpcEntry {
                anim_progress: 1.,
                ..entry(3, NpcPosture::DeadIntact)
            },
        );
        a.sync(&w, 0.01, |_| false);
        a.sync(&w, 0.01, |_| true);
        let b = a.live.get_mut(&7).unwrap().fall.as_mut().unwrap();
        assert!(b.late);
        b.body.advance(0.2, |_| Some(0.));
        send(&mut w, entry(4, NpcPosture::Standing));
        send(&mut w, entry(5, NpcPosture::KnockedDown));
        a.sync(&w, 0.01, |_| true);
        let b = a.live[&7].fall.as_ref().unwrap();
        assert!(!b.late && b.body.age < 0.01);
    }

    #[test]
    fn revived_npc_gets_up_gradually_even_without_an_explicit_getting_up_message() {
        let mut a = Actors::default();
        let mut w = Sector0ClientWorldState::default();
        send(&mut w, entry(1, NpcPosture::KnockedDown));
        a.sync(&w, 0.01, |_| true);
        let f = a.live.get_mut(&7).unwrap().fall.as_mut().unwrap();
        for _ in 0..15 {
            f.body.advance(0.1, |_| Some(0.));
        }
        let before = f.body.palette()[2].w_axis;
        send(&mut w, entry(2, NpcPosture::Standing));
        a.sync(&w, 0.01, |_| true);
        assert!(a.live[&7].fall.is_some());
        assert!((a.live[&7].palette().unwrap()[2].w_axis - before).length() < 0.03);
        for _ in 0..90 {
            a.sync(&w, 0.01, |_| true);
        }
        assert!(a.live[&7].fall.is_none());
    }

    #[test]
    fn interruption_starts_from_the_visible_recovery_pose() {
        let mut a = Actors::default();
        let mut w = Sector0ClientWorldState::default();
        send(&mut w, entry(1, NpcPosture::KnockedDown));
        a.sync(&w, 0.01, |_| true);
        let f = a.live.get_mut(&7).unwrap().fall.as_mut().unwrap();
        for _ in 0..15 {
            f.body.advance(0.1, |_| Some(0.));
        }
        send(
            &mut w,
            RagdollNpcEntry {
                anim_progress: 0.87,
                ..entry(2, NpcPosture::GettingUp)
            },
        );
        a.sync(&w, 0.01, |_| true);
        let before = a.live[&7].palette().unwrap()[2].w_axis;
        send(&mut w, entry(3, NpcPosture::KnockedDown));
        a.sync(&w, 0.01, |_| true);
        let after = a.live[&7].palette().unwrap()[2].w_axis;
        assert!((before - after).length() < 0.03);
    }

    #[test]
    fn body_stays_near_the_network_root_when_the_floor_disappears() {
        let mut a = Actors::default();
        let mut w = Sector0ClientWorldState::default();
        send(&mut w, entry(1, NpcPosture::DeadIntact));
        a.sync(&w, 0.01, |_| true);
        let b = &mut a.live.get_mut(&7).unwrap().fall.as_mut().unwrap().body;
        for _ in 0..35 {
            b.advance(0.1, |_| Some(0.));
        }
        // The game uses a 0.52-block radius for fallen actors.
        assert!(b.chest().with_y(0.).length() < 0.52);
        for _ in 0..12 {
            b.advance(0.1, |_| None);
        }
        assert!(b.chest().y > -0.36);
    }
    #[test]
    fn dimension_change_releases_only_the_previous_world_and_reordered_progress_is_ignored() {
        let mut w = Sector0ClientWorldState::default();
        w.set_npc_dimension("level:a");
        let p = RagdollNpcEntry {
            anim_progress: 0.85,
            ..entry(1, NpcPosture::GettingUp)
        };
        send(&mut w, p);
        send(
            &mut w,
            RagdollNpcEntry {
                anim_progress: 0.15,
                ..p
            },
        );
        assert_eq!(w.ragdoll_npcs.get(&7), Some(&p));
        w.set_npc_dimension("level:a");
        assert_eq!(w.ragdoll_npcs.get(&7), Some(&p));
        w.apply_server_message(&ServerMessage::RagdollNpcDespawn(7));
        send(&mut w, RagdollNpcEntry { npc_id: 10, ..p });
        w.set_npc_dimension("level:b");
        assert!(w.ragdoll_npcs.is_empty());
        send(&mut w, p);
        assert!(w.ragdoll_npcs.contains_key(&7));
    }
    #[test]
    fn invalid_coordinates_never_replace_a_valid_model() {
        let mut world = Sector0ClientWorldState::default();
        let walking = entry(3, NpcPosture::Standing);
        send(&mut world, walking);
        send(
            &mut world,
            RagdollNpcEntry {
                pos: [f64::NAN, 0., 0.],
                ..walking
            },
        );
        send(
            &mut world,
            RagdollNpcEntry {
                yaw_rad: f32::INFINITY,
                ..walking
            },
        );
        assert_eq!(world.ragdoll_npcs.get(&7), Some(&walking));
    }

    #[test]
    fn settled_corpse_still_triggers_gore_on_later_tank_crush_and_head_shot() {
        use sector0_protocol::messages::NpcFall;

        let mut world = Sector0ClientWorldState::default();
        let mut actors = Actors::default();
        let mut decals = Sector0DecalStore::default();

        // 1) Settled corpse (fall.age_ms = 2500) subsequently crushed by tank tracks.
        let mut crushed_npc = entry(1, NpcPosture::DeadIntact);
        crushed_npc.npc_id = 7;
        crushed_npc.fall = Some(NpcFall {
            generation: 1,
            age_ms: 2500,
            stagger: None,
        });
        send(&mut world, crushed_npc);
        actors.sync(&world, 0.016, |_| true);
        assert!(actors.live.get_mut(&7).unwrap().take_gore_event().is_none());

        crushed_npc.event_seq = 2;
        crushed_npc.posture = NpcPosture::DeadCrushed;
        crushed_npc.destroyed_zones_mask = 0x7E;
        crushed_npc.impulse = [3.2, 0.0, 0.0];
        send(&mut world, crushed_npc);
        actors.sync(&world, 0.016, |_| true);

        let (origin, dir, mask, is_crushed, seed) = actors
            .live
            .get_mut(&7)
            .unwrap()
            .take_gore_event()
            .expect("tank crush on 2.5s settled corpse must trigger gore burst");
        assert_eq!(mask, 0x7E);
        assert!(is_crushed);
        assert!((origin.y - 2.0) <= 0.30, "crush gore origin must stay near ground: {origin:?}");
        let mut crush_vfx = Sector0VfxPool::default();
        super::super::spawn_dismemberment_gore(
            &mut crush_vfx,
            &mut decals,
            None,
            origin,
            dir,
            mask,
            is_crushed,
            seed,
        );
        assert!(
            crush_vfx.particles.len() >= 52,
            "expected mist + 22 chunks + 30 droplets, got {}",
            crush_vfx.particles.len()
        );
        assert!(crush_vfx.particles.iter().all(|p| {
            p.pos_world.iter().all(|v| v.is_finite()) && p.vel.iter().all(|v| v.is_finite())
        }));
        assert!(actors.live.get_mut(&7).unwrap().take_gore_event().is_none());

        // 2) Settled corpse (fall.age_ms = 2500) subsequently gets head blown off by cannon.
        let mut shot_npc = entry(1, NpcPosture::DeadIntact);
        shot_npc.npc_id = 8;
        shot_npc.fall = Some(NpcFall {
            generation: 1,
            age_ms: 2500,
            stagger: None,
        });
        send(&mut world, shot_npc);
        actors.sync(&world, 0.016, |_| true);
        assert!(actors.live.get_mut(&8).unwrap().take_gore_event().is_none());

        shot_npc.event_seq = 2;
        shot_npc.posture = NpcPosture::DeadTornOpen;
        shot_npc.destroyed_zones_mask = 0x01;
        shot_npc.impulse = [5.0, 0.1, 0.0];
        send(&mut world, shot_npc);
        actors.sync(&world, 0.016, |_| true);

        let (head_origin, head_dir, head_mask, head_crushed, head_seed) = actors
            .live
            .get_mut(&8)
            .unwrap()
            .take_gore_event()
            .expect("cannon headshot on 2.5s settled corpse must trigger gore burst");
        assert_eq!(head_mask, 0x01);
        assert!(!head_crushed);
        let mut shot_vfx = Sector0VfxPool::default();
        super::super::spawn_dismemberment_gore(
            &mut shot_vfx,
            &mut decals,
            None,
            head_origin,
            head_dir,
            head_mask,
            head_crushed,
            head_seed,
        );
        assert!(
            shot_vfx.particles.len() >= 44,
            "expected mist + 16 chunks + 28 droplets, got {}",
            shot_vfx.particles.len()
        );
        assert!(
            shot_vfx.particles.iter().all(|p| p.vel[0] > 0.5),
            "exit-cone gore must shoot forward along shot direction"
        );

        // Skin cache keys distinguish crushed (`:c`) from torn-open corpses.
        let mut draws = Vec::new();
        actors.extract(None, None, &mut draws);
        let crushed_draw = draws.iter().find(|d| d.crushed).expect("crushed draw");
        assert!(crushed_draw.skin.key.ends_with(":d7e:c"));
        let shot_draw = draws.iter().find(|d| !d.crushed).expect("headshot draw");
        assert!(shot_draw.skin.key.ends_with(":d01"));

        // 3) Fresh 1-tick cannon kill fires on its first frame; late observer of 2.5s corpse does not.
        let mut fresh_kill = entry(1, NpcPosture::DeadTornOpen);
        fresh_kill.npc_id = 9;
        fresh_kill.destroyed_zones_mask = 0x01;
        fresh_kill.fall = Some(NpcFall {
            generation: 1,
            age_ms: 0,
            stagger: None,
        });
        let mut fresh_actor = Actor::new(fresh_kill);
        assert!(fresh_actor.take_gore_event().is_some());
        assert!(fresh_actor.take_gore_event().is_none());

        let mut late_corpse = entry(1, NpcPosture::DeadCrushed);
        late_corpse.npc_id = 10;
        late_corpse.destroyed_zones_mask = 0x7F;
        late_corpse.fall = Some(NpcFall {
            generation: 1,
            age_ms: 2500,
            stagger: None,
        });
        let mut late_actor = Actor::new(late_corpse);
        assert!(late_actor.take_gore_event().is_none());
    }
}
