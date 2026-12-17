//! Server NPCs never enter the native player entity table. Keep a single rig
//! per NPC, including during recovery, to avoid a standing duplicate.
use super::super::{avatar, local, medicine, peer};
use super::{
    PeerDraw, Pose, Sector0ClientWorldState, Skin, landing, sample_voxel_light, solver, terrain,
};
use crate::infantry::catalog::ClientWeaponCatalog;
use crate::protocol_bridge::Sector0ServerEvent;
use crate::tactical::presentation::Device;
use bevy::prelude::{MessageReader, Res, ResMut, Resource, Time};
use glam::{DVec3, Vec3};
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::BlockPos;
use sector0_medical::body_pose::{TreatmentMotion, balance::recovery};
use sector0_medical::{BodyZone as MedBodyZone, MedItemKind};
use sector0_protocol::messages::{
    BODY_ACTION_CLIMB_2B, BODY_ACTION_MANTLE_1B, BODY_ACTION_NONE, BODY_ACTION_RELOAD_DRY,
    BODY_ACTION_VAULT_1B, BodyZone as ProtoBodyZone, NPC_AI_EXT_HEALING, NPC_AI_EXT_MED_BANDAGE,
    NPC_AI_EXT_MED_MASK, NPC_AI_EXT_MED_PAINKILLER, NPC_AI_EXT_MED_SHIFT,
    NPC_AI_EXT_MED_TOURNIQUET, NPC_AI_EXT_PARKOUR_CLIMB_2B, NPC_AI_EXT_PARKOUR_MANTLE_1B,
    NPC_AI_EXT_PARKOUR_MASK, NPC_AI_EXT_PARKOUR_SHIFT, NPC_AI_EXT_PARKOUR_VAULT_1B,
    NPC_AI_EXT_PEEK_LEFT, NPC_AI_EXT_PEEK_RIGHT, NPC_AI_EXT_THROW_SMOKE,
    NPC_AI_EXT_THROWING_GRENADE, NPC_AI_FLAG_AIMING, NPC_AI_FLAG_CROUCHING, NPC_AI_FLAG_DOWNED,
    NPC_AI_FLAG_FIRING, NPC_AI_FLAG_FLASHLIGHT, NPC_AI_FLAG_LIMPING, NPC_AI_FLAG_RELOADING,
    NPC_AI_FLAG_SPRINTING, NPC_HELMET_VISUAL_6B47, NPC_HELMET_VISUAL_FAST,
    NPC_SKIN_VISUAL_NATO_PMC, NPC_VEST_VISUAL_6B45, NPC_VEST_VISUAL_JPC, NPC_WEAPON_VISUAL_AK12,
    NPC_WEAPON_VISUAL_AWM, NPC_WEAPON_VISUAL_DEAGLE, NPC_WEAPON_VISUAL_GLOCK17,
    NPC_WEAPON_VISUAL_M4A1, NPC_WEAPON_VISUAL_SVDS, NpcPosture, RagdollNpcEntry, mutilation_stage,
    sync_destroyed_mask_from_mutilation,
};
use std::collections::BTreeMap;
use std::f32::consts::{PI, TAU};

#[derive(Resource, Default)]
pub(crate) struct Actors {
    live: BTreeMap<u32, Actor>,
    skins: Vec<Skin>,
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
    prev_mutilation_mask: u16,
    prev_crushed: bool,
    last_weapon_visual_id: u8,
    weapon_dropped: bool,
    pending_weapon_drop: Option<(&'static str, DVec3, Vec3, f32, f32, u32)>,
    last_hit_local: Option<(Vec3, ProtoBodyZone)>,
    pool: super::Pool,
    lean_lat: f32,
    reload_blend: f32,
    prev_ai_flags: u8,
    prev_ai_ext_flags: u8,
    fire_retrigger_s: f32,
    heal_weight: f32,
    heal_progress: f32,
    last_heal: Option<(MedItemKind, MedBodyZone, f32, u8)>,
    throw_progress: f32,
    parkour_lip: Option<DVec3>,
    parkour_palm_side: Vec3,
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
    impact_foley_until: f32,
    arterial_accum: f32,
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
            clip: clip.into(),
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

fn recolor_skin(base: &Skin, key: &str, variant: u8) -> Skin {
    let mut pixels = base.pixels.to_vec();
    for (idx, px) in pixels.chunks_exact_mut(4).enumerate() {
        if px[3] == 0 {
            continue;
        }
        let x = (idx % 64) as u32;
        let y = (idx / 64) as u32;
        // Preserve exposed eye/face strip inside the balaclava.
        if (8..16).contains(&x) && (10..14).contains(&y) {
            continue;
        }
        let r = f32::from(px[0]);
        let g = f32::from(px[1]);
        let b = f32::from(px[2]);
        let luma = 0.299 * r + 0.587 * g + 0.114 * b;
        let (nr, ng, nb) = match variant {
            // 1 = RU Ratnik: rich EMR deep woodland green.
            1 => (r * 0.78, g * 1.08 + 4.0, b * 0.78),
            // 2 = NATO PMC: warm Coyote FDE / MultiCam tan.
            2 => {
                if luma < 36.0 {
                    (luma * 1.08 + 4.0, luma * 0.96 + 2.0, luma * 0.80)
                } else {
                    (luma * 1.34 + 14.0, luma * 1.14 + 8.0, luma * 0.82 + 2.0)
                }
            }
            // 3 = Bandit / Scav: dark charcoal jacket + dark slate-denim pants.
            _ => {
                let is_leg = (x < 16 && (16..48).contains(&y)) || (x < 32 && y >= 48);
                if is_leg {
                    (luma * 0.58 + 4.0, luma * 0.64 + 6.0, luma * 0.80 + 12.0)
                } else {
                    (luma * 0.68 + 2.0, luma * 0.66 + 2.0, luma * 0.70 + 3.0)
                }
            }
        };
        px[0] = nr.round().clamp(0.0, 255.0) as u8;
        px[1] = ng.round().clamp(0.0, 255.0) as u8;
        px[2] = nb.round().clamp(0.0, 255.0) as u8;
    }
    Skin {
        key: key.into(),
        pixels: pixels.into(),
        slim: base.slim,
    }
}

fn uniform_skins() -> Vec<Skin> {
    let Some(base) = uniform() else {
        return Vec::new();
    };
    let ratnik = recolor_skin(&base, "skin:sector0:npc_ru_ratnik", 1);
    let pmc = recolor_skin(&base, "skin:sector0:npc_nato_pmc", 2);
    let bandit = recolor_skin(&base, "skin:sector0:npc_bandit", 3);
    vec![base, ratnik, pmc, bandit]
}

fn med_action_spec(ai_ext_flags: u8) -> (MedItemKind, MedBodyZone, f32, u8) {
    let med_kind = (ai_ext_flags & NPC_AI_EXT_MED_MASK) >> NPC_AI_EXT_MED_SHIFT;
    match med_kind {
        NPC_AI_EXT_MED_TOURNIQUET => (MedItemKind::TourniquetCat, MedBodyZone::LeftArm, 3.5, 3),
        NPC_AI_EXT_MED_PAINKILLER => (MedItemKind::AnalginBlister, MedBodyZone::Head, 2.0, 2),
        NPC_AI_EXT_MED_BANDAGE => (MedItemKind::AsepticBandage, MedBodyZone::LeftArm, 3.6, 3),
        _ => (MedItemKind::AsepticBandage, MedBodyZone::LeftArm, 3.6, 3),
    }
}

fn grenade_device(e: &RagdollNpcEntry) -> Option<Device> {
    if e.ai_ext_flags & NPC_AI_EXT_THROW_SMOKE != 0 {
        Device::for_id("rdg2_smoke_grenade").or_else(|| Device::for_id("m67_frag_grenade"))
    } else if e.skin_visual_id == NPC_SKIN_VISUAL_NATO_PMC {
        Device::for_id("m67_frag_grenade")
    } else {
        Device::for_id("f1_frag_grenade")
    }
}

fn weapon_attachments(e: &RagdollNpcEntry, held: &str) -> [String; 5] {
    let mut out: [String; 5] = Default::default();
    if !held.is_empty() && e.ai_flags & NPC_AI_FLAG_FLASHLIGHT != 0 {
        out[3] = if e.skin_visual_id == NPC_SKIN_VISUAL_NATO_PMC {
            "attach:tac_peq15".into()
        } else {
            "attach:tac_klesh2ps".into()
        };
    }
    out
}

fn weapon_id_from_visual(weapon_visual_id: u8) -> &'static str {
    match weapon_visual_id {
        NPC_WEAPON_VISUAL_AK12 => "ak12_2023",
        NPC_WEAPON_VISUAL_M4A1 => "m4a1_block2",
        NPC_WEAPON_VISUAL_AWM => "awm_338",
        NPC_WEAPON_VISUAL_SVDS => "svds",
        NPC_WEAPON_VISUAL_GLOCK17 => "glock17",
        NPC_WEAPON_VISUAL_DEAGLE => "deagle_50",
        _ => "",
    }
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
    let held = weapon_id_from_visual(e.weapon_visual_id);
    ([helmet.into(), vest.into(), String::new()], held)
}

fn is_dead(e: &RagdollNpcEntry) -> bool {
    matches!(
        e.posture,
        NpcPosture::DeadIntact | NpcPosture::DeadCrushed | NpcPosture::DeadTornOpen
    )
}

fn is_downed(e: &RagdollNpcEntry) -> bool {
    e.posture == NpcPosture::KnockedDown && e.ai_flags & NPC_AI_FLAG_DOWNED != 0
}

/// Projects a root-local impact point onto the nearest of the 15 real Verlet joints
/// (`0=Pelvis/Stomach, 1=Neck/Thorax, 2=Head, 3..=5=RightArm, 6..=8=LeftArm,
/// 9..=11=RightLeg, 12..=14=LeftLeg`) and returns `(zone, nearest_joint_pos, dist_sq)`.
fn classify_fallen_hit_zone(joints: &[Vec3; 15], local_hit: Vec3) -> (ProtoBodyZone, Vec3, f32) {
    let mut best_idx = 1usize;
    let mut best_d2 = f32::INFINITY;
    for (idx, &jp) in joints.iter().enumerate() {
        let d2 = jp.distance_squared(local_hit);
        if d2 < best_d2 {
            best_d2 = d2;
            best_idx = idx;
        }
    }
    let zone = match best_idx {
        0 => ProtoBodyZone::Stomach,
        1 => ProtoBodyZone::Thorax,
        2 => ProtoBodyZone::Head,
        3..=5 => ProtoBodyZone::RightArm,
        6..=8 => ProtoBodyZone::LeftArm,
        9..=11 => ProtoBodyZone::RightLeg,
        _ => ProtoBodyZone::LeftLeg,
    };
    (zone, joints[best_idx], best_d2)
}

impl Actor {
    fn new(msg: RagdollNpcEntry) -> Self {
        // Fresh 1-tick cannon kill or instant track crush starts with cleared prev_* so
        // step() always emits the initial gore burst; late observers (age_ms >= 600) skip replay.
        let dead = is_dead(&msg);
        let fresh_spawn = msg.fall.is_none_or(|f| f.age_ms < 600);
        let prev_destroyed_mask = if !dead || fresh_spawn {
            0
        } else {
            msg.destroyed_zones_mask
        };
        let prev_mutilation_mask = if !dead || fresh_spawn {
            0
        } else {
            msg.mutilation_mask
        };
        let prev_crushed = if !dead || fresh_spawn {
            false
        } else {
            msg.posture == NpcPosture::DeadCrushed
        };
        let dropped_at_spawn = dead || is_downed(&msg);
        Self {
            pos: DVec3::from_array(msg.pos),
            yaw: PI + msg.yaw_rad,
            last_weapon_visual_id: if dropped_at_spawn { 0 } else { msg.weapon_visual_id },
            weapon_dropped: dropped_at_spawn,
            pending_weapon_drop: None,
            last_hit_local: None,
            msg,
            pose: Pose::default(),
            visible: false,
            feet: Default::default(),
            fall: None,
            generation: 0,
            wounds: Vec::new(),
            stained_skin: None,
            prev_destroyed_mask,
            prev_mutilation_mask,
            prev_crushed,
            pool: super::Pool::Waiting,
            lean_lat: 0.0,
            reload_blend: 0.0,
            prev_ai_flags: 0,
            prev_ai_ext_flags: 0,
            fire_retrigger_s: 0.0,
            heal_weight: 0.0,
            heal_progress: 0.0,
            last_heal: None,
            throw_progress: 0.0,
            parkour_lip: None,
            parkour_palm_side: Vec3::X,
        }
    }
    fn update(&mut self, e: RagdollNpcEntry, dt: f32, visible: bool) {
        let target = DVec3::from_array(e.pos);
        let last = self.msg;
        if !is_dead(&last) && !is_downed(&last) && last.weapon_visual_id != 0 {
            self.last_weapon_visual_id = last.weapon_visual_id;
        }
        if !is_dead(&e) && !is_downed(&e) {
            if e.weapon_visual_id != 0 {
                self.last_weapon_visual_id = e.weapon_visual_id;
            }
            self.weapon_dropped = false;
        }
        let interrupted = if (is_dead(&e) || e.posture == NpcPosture::KnockedDown)
            && self.fall.as_ref().is_some_and(|f| f.recovering.is_some())
        {
            self.palette()
        } else {
            None
        };
        if e.skin_visual_id != last.skin_visual_id {
            self.stained_skin = None;
        }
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
            let last_head_wound = self
                .wounds
                .last()
                .is_some_and(|w| w.0 == ProtoBodyZone::Head);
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
                if !late
                    && e.posture == NpcPosture::DeadIntact
                    && e.destroyed_zones_mask == 0
                    && e.mutilation_mask == 0
                    && (pattern.is_some() || (!last_head_wound && raw_impulse.length() < 4.5))
                {
                    let seed = e.npc_id.wrapping_mul(0x9e37_79b9)
                        ^ u32::from(e.fall.map_or(0, |fl| fl.generation));
                    body.enable_agonal_twitches(seed);
                }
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
                    impact_foley_until: 0.,
                    arterial_accum: 0.,
                }
            });
            if !jump && f.recovering.is_none() {
                let delta = (self.pos - old).as_vec3();
                if f.body.variant().is_some() {
                    f.body.carry_root(delta);
                    if delta.y.abs() > 1e-4 {
                        f.body.shift_origin(Vec3::new(0.0, delta.y, 0.0));
                    }
                } else if delta.length_squared() > 1e-8 {
                    f.body.shift_origin(delta);
                }
            } else if jump && f.recovering.is_none() {
                f.body.wake();
            }
            // Drop rifle the instant hands release it (either Downed or Dead); never drop twice
            // when a downed soldier later bleeds out or is executed, and never replay on late join.
            let loses_weapon = is_dead(&e) || downed;
            let fresh_drop = !jump || e.fall.is_none_or(|fl| fl.age_ms < 600);
            if loses_weapon && !self.weapon_dropped && fresh_drop {
                let vis = if self.last_weapon_visual_id != 0 {
                    self.last_weapon_visual_id
                } else if last.weapon_visual_id != 0 {
                    last.weapon_visual_id
                } else {
                    e.weapon_visual_id
                };
                let wid = weapon_id_from_visual(vis);
                if !wid.is_empty() {
                    let right = glam::Quat::from_rotation_y(self.yaw) * Vec3::X;
                    let hand_local = f.body.joints()[5];
                    let hand_pos = if hand_local.is_finite() {
                        self.pos + hand_local.as_dvec3()
                    } else {
                        self.pos + (Vec3::Y * 1.1 + right * 0.25).as_dvec3()
                    };
                    let raw_vel = Vec3::from_array(e.vel);
                    let actor_vel = if raw_vel.is_finite() && raw_vel.length_squared() > 0.01 {
                        raw_vel.clamp_length_max(8.0)
                    } else {
                        ((self.pos - old).as_vec3() / dt.max(0.01)).clamp_length_max(7.0)
                    };
                    let drop_vel = actor_vel * 0.65 + right * 0.9 + Vec3::Y * 0.7;
                    let seed = e.npc_id ^ u32::from(e.event_seq);
                    let delay_s = super::weapon_drop_delay(f.body.variant(), seed);
                    self.pending_weapon_drop =
                        Some((wid, hand_pos, drop_vel, self.yaw, delay_s, seed));
                }
                self.weapon_dropped = true;
                self.last_weapon_visual_id = 0;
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
                    let recorded_hit = self.last_hit_local.take().map(|(p, _)| p);
                    if raw_impulse.length() >= 4.5 && e.posture != NpcPosture::DeadCrushed {
                        f.body.kick_blast(impulse);
                    } else if e.posture != NpcPosture::DeadCrushed {
                        // First light hit during stagger visibly jolts the runner; headshot, heavy
                        // shot, or 2nd+ finishing shot drops them straight into directional ragdoll.
                        // Settled corpses visibly snap and rock on every follow-up shot.
                        let interrupt = raw_impulse.length() >= 2.85 || f.followup_hits >= 2;
                        let local_hit = recorded_hit.unwrap_or_else(|| f.body.chest());
                        f.body.hit_joint_impulse(
                            local_hit,
                            raw_impulse.clamp_length_max(3.4),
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
                if is_dead(&e) && f.downed {
                    if f.body.variant().is_none() {
                        f.body.release();
                    }
                    if e.posture == NpcPosture::DeadIntact
                        && e.destroyed_zones_mask == 0
                        && e.mutilation_mask == 0
                        && !last_head_wound
                        && raw_impulse.length() < 4.5
                    {
                        let seed = e.npc_id.wrapping_mul(0x9e37_79b9)
                            ^ u32::from(e.fall.map_or(0, |fl| fl.generation));
                        f.body.enable_agonal_twitches(seed);
                    }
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
            self.last_hit_local = None;
            self.feet = Default::default();
            self.pose = Pose::default();
            self.lean_lat = 0.0;
            self.reload_blend = 0.0;
            self.prev_ai_flags = 0;
            self.prev_ai_ext_flags = 0;
            self.fire_retrigger_s = 0.0;
            self.heal_weight = 0.0;
            self.heal_progress = 0.0;
            self.last_heal = None;
            self.throw_progress = 0.0;
        }
        let dt_safe = if dt.is_finite() {
            dt.clamp(0.0, 0.1)
        } else {
            0.0
        };
        let anim_prog = if e.anim_progress.is_finite() {
            e.anim_progress.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let speed = if jump {
            0.
        } else {
            ((self.pos - old).as_vec3().with_y(0.).length() / dt.max(1e-4)).min(7.)
        };
        let p = &mut self.pose;
        let flag = |bit| f32::from(e.ai_flags & bit != 0);
        peer::approach(&mut p.ads, flag(NPC_AI_FLAG_AIMING), dt_safe, 16.);
        peer::approach(&mut p.sprint, flag(NPC_AI_FLAG_SPRINTING), dt_safe, 12.);
        peer::approach(&mut p.crouch, flag(NPC_AI_FLAG_CROUCHING), dt_safe, 14.);
        peer::approach(&mut p.moving, (speed / 3.6).min(1.), dt_safe, 14.);
        let lean = if e.posture == NpcPosture::Leaning {
            0.38 * (PI * anim_prog).sin()
        } else {
            0.
        };
        peer::approach(
            &mut p.pitch,
            -lean - 0.09 * flag(NPC_AI_FLAG_LIMPING),
            dt_safe,
            14.,
        );

        // Smooth dt-independent lateral cover peek (-1 left, +1 right).
        let peek_left = e.ai_ext_flags & NPC_AI_EXT_PEEK_LEFT != 0;
        let peek_right = e.ai_ext_flags & NPC_AI_EXT_PEEK_RIGHT != 0;
        let target_lean_lat = match (peek_left, peek_right) {
            (true, false) => -1.0,
            (false, true) => 1.0,
            _ => 0.0,
        };
        peer::approach(&mut self.lean_lat, target_lean_lat, dt_safe, 10.0);
        if !self.lean_lat.is_finite() {
            self.lean_lat = 0.0;
        }
        self.lean_lat = self.lean_lat.clamp(-1.0, 1.0);
        p.lean_lat = self.lean_lat;

        // Recoil kick on firing rising edge (and cyclic re-pulse during sustained auto bursts).
        peer::approach(&mut p.kick, 0.0, dt_safe, 9.5);
        peer::approach(&mut p.ready, 0.0, dt_safe, 3.2);
        let firing = e.ai_flags & NPC_AI_FLAG_FIRING != 0;
        let was_firing = self.prev_ai_flags & NPC_AI_FLAG_FIRING != 0;
        if firing {
            self.fire_retrigger_s += dt_safe;
            if !was_firing || self.fire_retrigger_s >= 0.11 {
                p.kick = 1.0;
                p.ready = 1.0;
                self.fire_retrigger_s = 0.0;
            }
        } else {
            self.fire_retrigger_s = 0.0;
        }

        // Medical self-treatment with smooth entry/exit weight damping.
        let healing = e.ai_ext_flags & NPC_AI_EXT_HEALING != 0;
        let was_healing = self.prev_ai_ext_flags & NPC_AI_EXT_HEALING != 0;
        let throwing = !healing && e.ai_ext_flags & NPC_AI_EXT_THROWING_GRENADE != 0;
        if healing {
            let spec = med_action_spec(e.ai_ext_flags);
            self.last_heal = Some(spec);
            peer::approach(&mut self.heal_weight, 1.0, dt_safe, 12.0);
            if !was_healing || anim_prog + 0.35 < self.heal_progress {
                self.heal_progress = anim_prog;
            } else {
                peer::approach(&mut self.heal_progress, anim_prog, dt_safe, 18.0);
            }
            let (item, zone, duration, steps) = spec;
            p.treatment = Some(medicine::Action {
                motion: TreatmentMotion {
                    zone,
                    item,
                    progress: self.heal_progress.clamp(0.0, 1.0),
                    weight: self.heal_weight.clamp(0.0, 1.0),
                    other: false,
                },
                duration,
                steps,
            });
        } else if throwing {
            self.heal_weight = 0.0;
            self.last_heal = None;
            p.treatment = None;
        } else {
            peer::approach(&mut self.heal_weight, 0.0, dt_safe, 14.0);
            if self.heal_weight > 0.01
                && let Some((item, zone, duration, steps)) = self.last_heal
            {
                p.treatment = Some(medicine::Action {
                    motion: TreatmentMotion {
                        zone,
                        item,
                        progress: self.heal_progress.clamp(0.0, 1.0),
                        weight: self.heal_weight.clamp(0.0, 1.0),
                        other: false,
                    },
                    duration,
                    steps,
                });
            } else {
                self.heal_weight = 0.0;
                self.last_heal = None;
                p.treatment = None;
            }
        }

        // Grenade throw 3-phase operator sequence (pin -> cook windup -> whip release).
        p.device_time += dt_safe;
        let was_throwing = self.prev_ai_ext_flags & NPC_AI_EXT_THROWING_GRENADE != 0;
        let smoke_changed = (e.ai_ext_flags & NPC_AI_EXT_THROW_SMOKE)
            != (self.prev_ai_ext_flags & NPC_AI_EXT_THROW_SMOKE);
        if throwing {
            if let Some(device) = grenade_device(&e) {
                p.operator.held = Some(device);
            }
            peer::approach(&mut p.operator.raise, 1.0, dt_safe, 14.0);
            if !was_throwing || smoke_changed || anim_prog + 0.35 < self.throw_progress {
                self.throw_progress = anim_prog;
            } else {
                peer::approach(&mut self.throw_progress, anim_prog, dt_safe, 18.0);
            }
            let prog = self.throw_progress.clamp(0.0, 1.0);
            p.operator.grenade_underhand = false;
            if prog < 0.30 {
                p.operator.grenade_pin = true;
                p.operator.grenade_cook = false;
                p.operator.grenade_cook_t = 0.0;
                p.operator.grenade_throw = 0.0;
            } else if prog < 0.55 {
                p.operator.grenade_pin = true;
                p.operator.grenade_cook = true;
                p.operator.grenade_cook_t = (p.operator.grenade_cook_t + dt_safe).min(5.0);
                p.operator.grenade_throw = 0.0;
            } else {
                p.operator.grenade_pin = false;
                p.operator.grenade_cook = false;
                p.operator.grenade_cook_t = 0.0;
                let throw_u = ((prog - 0.55) / 0.45).clamp(0.0, 1.0);
                p.operator.grenade_throw = (1.0 - throw_u).max(0.01);
            }
            p.operator.advance_grenade_blends(dt_safe);
        } else if p.treatment.is_some() {
            p.operator.held = None;
            p.operator.raise = 0.0;
            p.operator.grenade_pin = false;
            p.operator.grenade_cook = false;
            p.operator.grenade_cook_t = 0.0;
            p.operator.grenade_throw = 0.0;
            p.operator.advance_grenade_blends(dt_safe);
        } else {
            p.operator.grenade_pin = false;
            p.operator.grenade_cook = false;
            p.operator.grenade_cook_t = 0.0;
            p.operator.grenade_throw = (p.operator.grenade_throw - dt_safe * 3.0).max(0.0);
            peer::approach(&mut p.operator.raise, 0.0, dt_safe, 14.0);
            p.operator.advance_grenade_blends(dt_safe);
            if p.operator.raise < 0.02 && p.operator.grenade_throw <= 0.001 {
                p.operator.held = None;
                p.operator.raise = 0.0;
            }
        }

        // Reloading / Parkour climbing (`Mantle1B`, `Vault1B`, `Climb2B`) state machine.
        let parkour_code =
            (e.ai_ext_flags & NPC_AI_EXT_PARKOUR_MASK) >> NPC_AI_EXT_PARKOUR_SHIFT;
        let prev_parkour_code =
            (self.prev_ai_ext_flags & NPC_AI_EXT_PARKOUR_MASK) >> NPC_AI_EXT_PARKOUR_SHIFT;
        let reloading =
            parkour_code == 0 && !healing && !throwing && e.ai_flags & NPC_AI_FLAG_RELOADING != 0;
        let was_reloading = self.prev_ai_flags & NPC_AI_FLAG_RELOADING != 0;
        if parkour_code != 0 {
            p.action = match parkour_code {
                NPC_AI_EXT_PARKOUR_MANTLE_1B => BODY_ACTION_MANTLE_1B,
                NPC_AI_EXT_PARKOUR_VAULT_1B => BODY_ACTION_VAULT_1B,
                NPC_AI_EXT_PARKOUR_CLIMB_2B => BODY_ACTION_CLIMB_2B,
                _ => BODY_ACTION_NONE,
            };
            if prev_parkour_code != parkour_code || anim_prog + 0.35 < p.progress {
                p.progress = anim_prog;
                self.parkour_lip = None;
            } else {
                peer::approach(&mut p.progress, anim_prog, dt_safe, 20.0);
            }
            p.progress = p.progress.clamp(0.0, 1.0);
            p.moving = 0.0;
            self.reload_blend = 0.0;
        } else if reloading {
            self.parkour_lip = None;
            p.ledge = None;
            p.palm_side = None;
            peer::approach(&mut self.reload_blend, 1.0, dt_safe, 12.0);
            p.action = BODY_ACTION_RELOAD_DRY;
            if !was_reloading || anim_prog + 0.35 < p.progress {
                p.progress = anim_prog;
            } else {
                peer::approach(&mut p.progress, anim_prog, dt_safe, 18.0);
            }
            p.progress = p.progress.clamp(0.0, 1.0);
        } else {
            self.parkour_lip = None;
            p.ledge = None;
            p.palm_side = None;
            peer::approach(&mut self.reload_blend, 0.0, dt_safe, 14.0);
            if matches!(
                p.action,
                BODY_ACTION_MANTLE_1B | BODY_ACTION_VAULT_1B | BODY_ACTION_CLIMB_2B
            ) {
                p.action = BODY_ACTION_NONE;
                p.progress = 0.0;
            } else if p.action == BODY_ACTION_RELOAD_DRY {
                if self.reload_blend < 0.02 || p.treatment.is_some() || p.operator.held.is_some() {
                    p.action = BODY_ACTION_NONE;
                    p.progress = 0.0;
                    self.reload_blend = 0.0;
                } else {
                    let exit_target = if p.progress >= 0.5 { 1.0 } else { 0.0 };
                    peer::approach(&mut p.progress, exit_target, dt_safe, 14.0);
                }
            }
        }

        self.prev_ai_flags = e.ai_flags;
        self.prev_ai_ext_flags = e.ai_ext_flags;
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
        // Strict dead-only client gate: never emit gore or dismemberment on living/downed NPCs.
        if !is_dead(&self.msg) {
            self.prev_destroyed_mask = 0;
            self.prev_mutilation_mask = 0;
            self.prev_crushed = false;
            return None;
        }
        let mask = self.msg.destroyed_zones_mask
            | (sync_destroyed_mask_from_mutilation(0, self.msg.mutilation_mask) & 0x7F);
        let crushed = self.msg.posture == NpcPosture::DeadCrushed;
        let newly_mask = mask & !self.prev_destroyed_mask;
        let (escalated_bits, newly_crushed_zone) =
            super::merge_mutilation_mask(&mut self.prev_mutilation_mask, self.msg.mutilation_mask);
        let newly_crushed = crushed && !self.prev_crushed;
        self.prev_destroyed_mask = mask;
        self.prev_crushed = crushed;
        let effective_mask = newly_mask | escalated_bits;
        if effective_mask == 0 && !newly_crushed {
            return None;
        }
        let crush_burst = crushed
            && (newly_crushed || newly_crushed_zone || self.msg.mutilation_mask == 0);
        let pal = self.palette();
        let gore_origin =
            super::gore_origin_for_mask(self.pos, pal.as_deref(), effective_mask, crush_burst);
        let raw_impulse = Vec3::from_array(self.msg.impulse);
        let dir = if raw_impulse.is_finite() {
            raw_impulse
        } else {
            Vec3::ZERO
        };
        Some((
            gore_origin,
            dir,
            effective_mask,
            crush_burst,
            self.msg.npc_id ^ u32::from(self.msg.event_seq),
        ))
    }
}

impl Actors {
    fn skin_for(&self, visual_id: u8) -> Option<&Skin> {
        self.skins
            .get(usize::from(visual_id))
            .or_else(|| self.skins.first())
    }

    fn record_bullet_impact(&mut self, imp: &sector0_protocol::messages::WeaponBulletImpactMsg) {
        if self.live.is_empty()
            || imp.material_class != 8
            || !imp.pos.iter().all(|v| v.is_finite())
        {
            return;
        }
        let hit = DVec3::from_array(imp.pos);
        let Actors { live, skins, .. } = self;
        let best = live
            .iter_mut()
            .filter_map(|(_, a)| {
                if let Some(f) = a.fall.as_ref() {
                    let local_hit = (hit - a.pos).as_vec3();
                    let (zone, _, d2) = classify_fallen_hit_zone(&f.body.joints(), local_hit);
                    (d2 <= 0.65 * 0.65).then_some((a, d2, Some((zone, local_hit))))
                } else {
                    let dx = hit.x - a.pos.x;
                    let dz = hit.z - a.pos.z;
                    let dy = hit.y - a.pos.y;
                    let h2 = (dx * dx + dz * dz) as f32;
                    (h2 <= 0.85 * 0.85 && (-0.25..=2.05).contains(&dy)).then_some((a, h2, None))
                }
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((actor, _, fallen_hit)) = best {
            let local = glam::Quat::from_rotation_y(-actor.yaw) * (hit - actor.pos).as_vec3();
            let dy = hit.y - actor.pos.y;
            let (zone, side) = if let Some((fallen_zone, local_hit)) = fallen_hit {
                // Compute impact face in the fallen ragdoll's actual torso orientation (not standing yaw).
                let fallen_side = if let Some(f) = actor.fall.as_ref() {
                    let j = f.body.joints();
                    let up = (j[2] - j[4]).normalize_or(Vec3::Y);
                    let right = (j[3] - j[6]).normalize_or(Vec3::X);
                    let front = up.cross(right).normalize_or(Vec3::NEG_Z);
                    let rel = local_hit - super::joint_pos_for_zone(&f.body, fallen_zone);
                    let df = rel.dot(front);
                    let dr = rel.dot(right);
                    if df.abs() >= dr.abs() {
                        u8::from(df < 0.0)
                    } else if dr > 0.0 {
                        2
                    } else {
                        3
                    }
                } else {
                    0
                };
                (fallen_zone, fallen_side)
            } else {
                let z = if dy >= 1.42 {
                    ProtoBodyZone::Head
                } else if dy >= 0.72 {
                    if local.x > 0.22 {
                        ProtoBodyZone::RightArm
                    } else if local.x < -0.22 {
                        ProtoBodyZone::LeftArm
                    } else if dy >= 1.06 {
                        ProtoBodyZone::Thorax
                    } else {
                        ProtoBodyZone::Stomach
                    }
                } else if local.x >= 0.0 {
                    ProtoBodyZone::RightLeg
                } else {
                    ProtoBodyZone::LeftLeg
                };
                let s = if local.z.abs() >= local.x.abs() {
                    u8::from(local.z > 0.0)
                } else if local.x > 0.0 {
                    2
                } else {
                    3
                };
                (z, s)
            };
            let hash =
                (imp.pos[0].to_bits() as u32) ^ (imp.pos[1].to_bits() as u32).rotate_left(5);
            let u = 48u8.saturating_add((hash % 160) as u8);
            let v = 40u8.saturating_add(((hash >> 8) % 168) as u8);
            if actor.wounds.len() < 16
                && let Some(base_skin) = skins
                    .get(usize::from(actor.msg.skin_visual_id))
                    .or_else(|| skins.first())
            {
                actor.wounds.push((zone, side, u, v));
                let skin = actor.stained_skin.get_or_insert_with(|| base_skin.clone());
                super::paint_wound_mark(skin, zone, side, u, v);
            }
            // Store only the localized 15-bone hit point so actors.sync() drives a single
            // impulse per bullet instead of double-striking the corpse.
            if let Some((_, local_hit)) = fallen_hit {
                actor.last_hit_local = Some((local_hit, zone));
            }
        }
    }

    fn sync_with_events<'a>(
        &mut self,
        messages: impl IntoIterator<Item = &'a sector0_protocol::messages::ServerMessage>,
        world: &Sector0ClientWorldState,
        dt: f32,
        visible: impl Fn(DVec3) -> bool,
    ) {
        for msg in messages {
            if let sector0_protocol::messages::ServerMessage::WeaponBulletImpact(imp) = msg {
                self.record_bullet_impact(imp);
            }
        }
        self.sync(world, dt, visible);
    }

    fn sync(&mut self, world: &Sector0ClientWorldState, dt: f32, visible: impl Fn(DVec3) -> bool) {
        if self.dimension != world.npc_dimension {
            self.dimension.clone_from(&world.npc_dimension);
            self.live.clear();
        }
        self.live
            .retain(|id, _| world.ragdoll_npcs.contains_key(id));
        if !world.ragdoll_npcs.is_empty() && self.skins.is_empty() {
            self.skins = uniform_skins();
        }
        for (&id, &e) in &world.ragdoll_npcs {
            // Blast-torn NPCs (FPV / Shahed kills with `ZONE_BIT_OBLITERATED` = 128) keep a visible
            // torn-open corpse (`destroyed_mask & 0x7F`), matching `PlayerCorpseEntity`, instead of vanishing.
            let draw = visible(DVec3::from_array(e.pos));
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
        if self.skins.is_empty() {
            return;
        }
        for (&id, a) in &self.live {
            if !a.visible {
                continue;
            }
            let Some(base_skin) = self.skin_for(a.msg.skin_visual_id) else {
                continue;
            };
            let (block, sky) = sample_voxel_light(columns, a.pos.to_array());
            let (gear, held) = display_keys(&a.msg);
            let held = if a.fall.is_some() { "" } else { held };
            let (weapon, attachments) = if a.fall.is_some() {
                (String::new(), Default::default())
            } else if let Some(action) = a.pose.treatment {
                (format!("medicine:{}", action.id()), Default::default())
            } else if let Some(device) = a.pose.operator.held {
                (
                    format!("{}:{}", device.geo_prefix(), device.id()),
                    Default::default(),
                )
            } else if !held.is_empty() {
                (format!("weapon:{held}"), weapon_attachments(&a.msg, held))
            } else {
                (String::new(), Default::default())
            };
            let length = catalog
                .and_then(|c| c.render_spec(held))
                .map_or(1., |spec| spec.length_m);
            let dead = is_dead(&a.msg);
            let mutilation_mask = if dead { a.msg.mutilation_mask } else { 0 };
            let destroyed_mask = if dead {
                (a.msg.destroyed_zones_mask
                    | sync_destroyed_mask_from_mutilation(0, mutilation_mask))
                    & 0x7F
            } else {
                0
            };
            let crushed = dead && a.msg.posture == NpcPosture::DeadCrushed;
            let mut draw_skin = a.stained_skin.as_ref().unwrap_or(base_skin).clone();
            if destroyed_mask != 0 || mutilation_mask != 0 || crushed {
                draw_skin
                    .key
                    .push_str(&format!(":d{destroyed_mask:02x}:m{mutilation_mask:04x}"));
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
                weapon,
                attachments,
                light: [block, sky],
                length,
                destroyed_mask,
                mutilation_mask,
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
                    "mutilation_mask":a.msg.mutilation_mask,
                    "destroyed_mask":a.msg.destroyed_zones_mask,
                    "generation":a.msg.fall.map(|f| f.generation),
                    "server_ms":a.msg.fall.map(|f| f.age_ms),
                    "variant":a.fall.as_ref().and_then(|f|f.variant),
                    "reactions":a.fall.as_ref().map(|f|f.reactions),
                    "voices":a.fall.as_ref().map(|f|f.voices),
                    "joints":a.fall.as_ref().map(|f|f.body.joints().map(|p| (a.pos+p.as_dvec3()).to_array())),
                    "draw":a.visible && !self.skins.is_empty(),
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
    mut fx: super::FallEffects,
) {
    let dt = time.delta_secs();
    let terrain = columns.as_deref().zip(blocks.as_deref());
    // Read WeaponBulletImpact before actors.sync() so wound marks and last_hit_local are
    // recorded first and Actor::update() applies a single localized impulse per bullet.
    actors.sync_with_events(
        server_events.read().map(|ev| &ev.message),
        &world,
        dt,
        |pos| {
            terrain.is_some_and(|(cols, _)| {
                let p = pos.floor().as_ivec3();
                cols.block(BlockPos::new(p.x, p.y, p.z)).is_ok()
            })
        },
    );
    for a in actors.live.values_mut() {
        if let Some((wid, hand_pos, vel, yaw, delay_s, seed)) = a.pending_weapon_drop.take()
            && let Some(dropped) = fx.dropped_weapons.as_deref_mut()
        {
            dropped.spawn(wid, hand_pos, vel, yaw, delay_s, seed);
        }
    }
    let Some((cols, blocks)) = terrain else {
        return;
    };
    let mut solids = Vec::new();
    for (&id, a) in &mut actors.live {
        if matches!(
            a.pose.action,
            BODY_ACTION_MANTLE_1B | BODY_ACTION_VAULT_1B | BODY_ACTION_CLIMB_2B
        ) && a.fall.is_none()
        {
            let facing = glam::Quat::from_rotation_y(a.yaw);
            if a.parkour_lip.is_none() && a.pose.progress < 0.45 {
                let fwd = (facing * glam::Vec3::NEG_Z).as_dvec3();
                a.parkour_palm_side = facing * glam::Vec3::X;
                a.parkour_lip = peer::find_lip(a.pos, fwd, |x, y, z| {
                    crate::infantry::control::is_solid_voxel(cols, blocks, x, y, z)
                });
            }
            a.pose.ledge = a.parkour_lip.and_then(|at| {
                let local = facing.inverse() * (at - a.pos).as_vec3();
                a.pose.palm_side = Some(facing.inverse() * a.parkour_palm_side);
                (local.is_finite() && local.length_squared() < 9.).then_some(local)
            });
        }
        if let Some((gore_origin, dir, newly_mask, crushed, seed)) = a.take_gore_event() {
            super::spawn_dismemberment_gore(
                &mut fx.vfx,
                &mut fx.decals,
                terrain,
                gore_origin,
                dir,
                newly_mask,
                crushed,
                seed,
                fx.blood_soak.as_deref_mut(),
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
            fx.sounds.write(s);
            f.voices += 1;
        }
        f.body.advance_on(dt, &solids);
        let has_helmet = a.msg.helmet_visual_id != 0
            && (a.msg.destroyed_zones_mask & 0x01) == 0
            && mutilation_stage(a.msg.mutilation_mask, ProtoBodyZone::Head) == 0;
        super::emit_body_impact_foley(
            cols,
            blocks,
            a.pos,
            &mut f.body,
            &mut f.landing,
            &mut f.impact_foley_until,
            before,
            dt,
            id,
            has_helmet,
            &mut fx.vfx,
            &mut fx.sounds,
        );
        super::tick_throat_arterial_spray(
            &mut fx.vfx,
            a.pos,
            &f.body,
            f.variant,
            &mut f.arterial_accum,
            dt,
            id ^ u32::from(f.generation),
        );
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
            a.pool.tick(&mut fx.decals, id ^ 0x4000_0000, dt, landing_pool);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::decal_pass::Sector0DecalStore;
    use crate::render::vfx_pass::Sector0VfxPool;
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
            ai_ext_flags: 0,
            skin_visual_id: 0,
            mutilation_mask: 0,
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
        assert!(
            b.chest().y < -0.5,
            "body must fall into the open crater instead of hovering: y={}",
            b.chest().y
        );

        // Moving the server root down into a crater shifts the local skeleton and wakes it.
        let mut crater_entry = entry(2, NpcPosture::DeadIntact);
        crater_entry.pos[1] = 0.0;
        let before_world_y = a.live[&7].pos.y + f64::from(a.live[&7].fall.as_ref().unwrap().body.chest().y);
        send(&mut w, crater_entry);
        a.sync(&w, 0.05, |_| true);
        let after_world_y = a.live[&7].pos.y + f64::from(a.live[&7].fall.as_ref().unwrap().body.chest().y);
        assert!(
            (after_world_y - before_world_y).abs() < 0.02,
            "origin shift must preserve world chest height without snapping ({before_world_y} -> {after_world_y})"
        );
        assert!(!a.live[&7].fall.as_ref().unwrap().body.settled());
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
        let mut soak = super::super::VehicleBloodSoakQueue::default();
        super::super::spawn_dismemberment_gore(
            &mut crush_vfx,
            &mut decals,
            None,
            origin,
            dir,
            mask,
            is_crushed,
            seed,
            Some(&mut soak),
        );
        assert_eq!(soak.0.len(), 1, "tank crush must enqueue VehicleBloodSoakEvent");
        assert!(
            crush_vfx.particles.len() >= 52,
            "expected mist + 26 chunks + 34 droplets, got {}",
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
            None,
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

        // Skin cache keys distinguish crushed (`:d..:m..:c`) from torn-open corpses.
        let mut draws = Vec::new();
        actors.extract(None, None, &mut draws);
        let crushed_draw = draws.iter().find(|d| d.crushed).expect("crushed draw");
        assert!(crushed_draw.skin.key.ends_with(":d7e:m0000:c"));
        let shot_draw = draws.iter().find(|d| !d.crushed).expect("headshot draw");
        assert!(shot_draw.skin.key.ends_with(":d01:m0000"));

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

    #[test]
    fn living_npc_animations_reload_fire_peek_heal_grenade_flashlight_and_skins() {
        use sector0_protocol::messages::{
            NPC_SKIN_VISUAL_BANDIT, NPC_SKIN_VISUAL_DEFAULT, NPC_SKIN_VISUAL_RU_RATNIK,
        };

        // 1) Reloading maps NPC_AI_FLAG_RELOADING -> BODY_ACTION_RELOAD_DRY + clamped progress,
        //    and Firing triggers rising-edge kick=1.0 with dt-independent decay.
        let mut e = entry(1, NpcPosture::Standing);
        e.weapon_visual_id = NPC_WEAPON_VISUAL_AK12;
        e.ai_flags = NPC_AI_FLAG_RELOADING | NPC_AI_FLAG_FIRING;
        e.anim_progress = 0.42;
        let mut actor = Actor::new(e);
        actor.update(e, 0.016, true);
        assert_eq!(actor.pose.action, BODY_ACTION_RELOAD_DRY);
        assert!((actor.pose.progress - 0.42).abs() < 1e-4);
        assert!((actor.pose.kick - 1.0).abs() < 1e-4);

        // NaN anim_progress never corrupts pose.progress.
        e.anim_progress = f32::NAN;
        e.ai_flags = NPC_AI_FLAG_RELOADING;
        actor.update(e, 0.016, true);
        assert!(actor.pose.progress.is_finite());
        assert!(actor.pose.kick < 1.0 && actor.pose.kick > 0.5);

        // Clearing reload glides smoothly back to BODY_ACTION_NONE.
        e.ai_flags = 0;
        e.anim_progress = 0.0;
        for _ in 0..40 {
            actor.update(e, 0.016, true);
        }
        assert_eq!(actor.pose.action, BODY_ACTION_NONE);
        assert!(actor.pose.kick < 0.05);

        // 2) Lateral cover peek damps smoothly left/right with zero 1-frame snap.
        e.ai_ext_flags = NPC_AI_EXT_PEEK_LEFT;
        actor.update(e, 0.016, true);
        assert!(
            actor.pose.lean_lat < -0.05 && actor.pose.lean_lat > -0.35,
            "peek left must damp smoothly, got {}",
            actor.pose.lean_lat
        );
        for _ in 0..30 {
            actor.update(e, 0.016, true);
        }
        assert!(actor.pose.lean_lat < -0.95);

        e.ai_ext_flags = NPC_AI_EXT_PEEK_RIGHT;
        actor.update(e, 0.016, true);
        let first_step = actor.pose.lean_lat;
        assert!(first_step < 0.0, "switching peek side must cross smoothly, got {first_step}");
        for _ in 0..45 {
            actor.update(e, 0.016, true);
        }
        assert!(actor.pose.lean_lat > 0.95);

        // 3) Healing synthesizes pose.treatment and extracts exact medicine:* keys.
        let mut world = Sector0ClientWorldState::default();
        let mut actors = Actors::default();
        for (i, (med_bits, expected_weapon, expected_kind)) in [
            (
                NPC_AI_EXT_MED_BANDAGE << NPC_AI_EXT_MED_SHIFT,
                "medicine:aseptic_bandage",
                MedItemKind::AsepticBandage,
            ),
            (
                NPC_AI_EXT_MED_TOURNIQUET << NPC_AI_EXT_MED_SHIFT,
                "medicine:tourniquet_cat",
                MedItemKind::TourniquetCat,
            ),
            (
                NPC_AI_EXT_MED_PAINKILLER << NPC_AI_EXT_MED_SHIFT,
                "medicine:analgin_blister",
                MedItemKind::AnalginBlister,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let mut heal_e = entry(10 + i as u16, NpcPosture::Standing);
            heal_e.weapon_visual_id = NPC_WEAPON_VISUAL_AK12;
            heal_e.ai_ext_flags = NPC_AI_EXT_HEALING | med_bits;
            heal_e.anim_progress = 0.5;
            send(&mut world, heal_e);
            actors.sync(&world, 0.02, |_| true);
            let mut draws = Vec::new();
            actors.extract(None, None, &mut draws);
            assert_eq!(draws.len(), 1);
            let treatment = draws[0]
                .pose
                .treatment
                .expect("healing NPC must populate pose.treatment");
            assert_eq!(treatment.motion.item, expected_kind);
            assert_eq!(draws[0].weapon, expected_weapon);
            assert!(draws[0].attachments.iter().all(String::is_empty));
        }

        // 4) Throwing grenade sets pose.operator.held and extracts ordnance:* (frag + smoke).
        let mut frag_e = entry(13, NpcPosture::Standing);
        frag_e.weapon_visual_id = NPC_WEAPON_VISUAL_AK12;
        frag_e.ai_ext_flags = NPC_AI_EXT_THROWING_GRENADE;
        frag_e.anim_progress = 0.65;
        send(&mut world, frag_e);
        actors.sync(&world, 0.02, |_| true);
        let mut draws = Vec::new();
        actors.extract(None, None, &mut draws);
        assert_eq!(draws.len(), 1);
        assert!(draws[0].pose.operator.held.is_some());
        assert!(draws[0].pose.operator.grenade_throw > 0.0);
        assert_eq!(draws[0].weapon, "ordnance:f1_frag_grenade");

        let mut smoke_e = entry(14, NpcPosture::Standing);
        smoke_e.weapon_visual_id = NPC_WEAPON_VISUAL_M4A1;
        smoke_e.skin_visual_id = NPC_SKIN_VISUAL_NATO_PMC;
        smoke_e.ai_ext_flags = NPC_AI_EXT_THROWING_GRENADE | NPC_AI_EXT_THROW_SMOKE;
        smoke_e.anim_progress = 0.4;
        send(&mut world, smoke_e);
        actors.sync(&world, 0.02, |_| true);
        draws.clear();
        actors.extract(None, None, &mut draws);
        assert_eq!(draws[0].weapon, "ordnance:m67_frag_grenade");
        assert!(draws[0].pose.operator.grenade_cook);

        // 5) Tactical flashlight attaches real slot_tactical_side asset on armed NPCs.
        let mut ru_light = entry(15, NpcPosture::Standing);
        ru_light.npc_id = 8;
        ru_light.weapon_visual_id = NPC_WEAPON_VISUAL_AK12;
        ru_light.skin_visual_id = NPC_SKIN_VISUAL_RU_RATNIK;
        ru_light.ai_flags = NPC_AI_FLAG_FLASHLIGHT;
        let mut pmc_light = entry(16, NpcPosture::Standing);
        pmc_light.npc_id = 9;
        pmc_light.weapon_visual_id = NPC_WEAPON_VISUAL_M4A1;
        pmc_light.skin_visual_id = NPC_SKIN_VISUAL_NATO_PMC;
        pmc_light.ai_flags = NPC_AI_FLAG_FLASHLIGHT;
        send(&mut world, ru_light);
        send(&mut world, pmc_light);
        actors.sync(&world, 0.02, |_| true);
        draws.clear();
        actors.extract(None, None, &mut draws);
        let ru_draw = draws
            .iter()
            .find(|d| (d.entity & 0x007f_ffff) == 8)
            .expect("RU flashlight NPC draw");
        assert_eq!(ru_draw.weapon, "weapon:ak12_2023");
        assert_eq!(ru_draw.attachments[3], "attach:tac_klesh2ps");
        let pmc_draw = draws
            .iter()
            .find(|d| (d.entity & 0x007f_ffff) == 9)
            .expect("PMC flashlight NPC draw");
        assert_eq!(pmc_draw.weapon, "weapon:m4a1_block2");
        assert_eq!(pmc_draw.attachments[3], "attach:tac_peq15");
        assert!(weapon_attachments(&ru_light, "")[3].is_empty());

        // 6) Faction skins 0..=3 are distinct valid 64x64 skins, and unknown IDs fall back safely.
        assert_eq!(actors.skins.len(), 4);
        let mut keys = std::collections::HashSet::new();
        for id in [
            NPC_SKIN_VISUAL_DEFAULT,
            NPC_SKIN_VISUAL_RU_RATNIK,
            NPC_SKIN_VISUAL_NATO_PMC,
            NPC_SKIN_VISUAL_BANDIT,
        ] {
            let s = actors.skin_for(id).expect("skin variant");
            assert_eq!(s.pixels.len(), 64 * 64 * 4);
            assert!(keys.insert(s.key.clone()), "duplicate skin key {}", s.key);
        }
        assert_eq!(
            actors.skin_for(99).expect("fallback").key,
            actors.skin_for(NPC_SKIN_VISUAL_DEFAULT).expect("default").key
        );
    }

    #[test]
    fn dead_only_gate_strips_gore_from_living_and_downed_npcs() {
        use sector0_protocol::messages::{MUTILATION_STAGE_PARTIAL, set_mutilation_stage};
        let mut world = Sector0ClientWorldState::default();
        let mut actors = Actors::default();
        let head_stage1 = set_mutilation_stage(0, ProtoBodyZone::Head, MUTILATION_STAGE_PARTIAL);

        for (seq, posture, ai_flags) in [
            (1, NpcPosture::Standing, 0),
            (2, NpcPosture::KnockedDown, NPC_AI_FLAG_DOWNED),
        ] {
            let mut e = entry(seq, posture);
            e.ai_flags = ai_flags;
            e.destroyed_zones_mask = 0x07;
            e.mutilation_mask = head_stage1;
            send(&mut world, e);
            actors.sync(&world, 0.016, |_| true);
            assert!(
                actors.live.get_mut(&7).unwrap().take_gore_event().is_none(),
                "living/downed NPC ({posture:?}) must never emit gore events"
            );
            let mut draws = Vec::new();
            actors.extract(None, None, &mut draws);
            assert_eq!(draws.len(), 1);
            assert_eq!(draws[0].destroyed_mask, 0);
            assert_eq!(draws[0].mutilation_mask, 0);
            assert!(!draws[0].crushed);
            assert!(!draws[0].skin.key.contains(":d"));
        }

        // Once dead, mutilation_mask propagates and triggers gore cleanly.
        let mut dead = entry(3, NpcPosture::DeadTornOpen);
        dead.destroyed_zones_mask = 0;
        dead.mutilation_mask = head_stage1;
        send(&mut world, dead);
        actors.sync(&world, 0.016, |_| true);
        let (_, _, gore_mask, gore_crushed, _) = actors
            .live
            .get_mut(&7)
            .unwrap()
            .take_gore_event()
            .expect("dead NPC stage-1 head mutilation must trigger gore");
        assert_eq!(gore_mask, 0x01);
        assert!(!gore_crushed);
        let mut draws = Vec::new();
        actors.extract(None, None, &mut draws);
        assert_eq!(draws[0].mutilation_mask, head_stage1);
        assert!(draws[0].skin.key.ends_with(&format!(":d00:m{head_stage1:04x}")));
    }

    #[test]
    fn fifteen_bone_finishing_shot_classifies_lying_head_and_limbs_accurately() {
        let mut a = Actors::default();
        let mut w = Sector0ClientWorldState::default();
        let mut dead = entry(1, NpcPosture::DeadIntact);
        dead.impulse = [1.8, 0.0, 0.0];
        send(&mut w, dead);
        a.sync(&w, 0.016, |_| true);
        let f = a.live.get_mut(&7).unwrap().fall.as_mut().unwrap();
        for _ in 0..350 {
            f.body.advance(0.01, |_| Some(0.));
        }
        let joints = f.body.joints();
        // Lying corpse head is well below standing dy >= 1.42.
        assert!(joints[2].y < 0.65, "expected lying head, got y={}", joints[2].y);
        assert_eq!(classify_fallen_hit_zone(&joints, joints[0]).0, ProtoBodyZone::Stomach);
        assert_eq!(classify_fallen_hit_zone(&joints, joints[1]).0, ProtoBodyZone::Thorax);
        assert_eq!(classify_fallen_hit_zone(&joints, joints[2]).0, ProtoBodyZone::Head);
        assert_eq!(classify_fallen_hit_zone(&joints, joints[5]).0, ProtoBodyZone::RightArm);
        assert_eq!(classify_fallen_hit_zone(&joints, joints[8]).0, ProtoBodyZone::LeftArm);
        assert_eq!(classify_fallen_hit_zone(&joints, joints[11]).0, ProtoBodyZone::RightLeg);
        assert_eq!(classify_fallen_hit_zone(&joints, joints[14]).0, ProtoBodyZone::LeftLeg);

        // Localized finishing-shot hit_joint_impulse jerks the struck head joint.
        let head_before = joints[2];
        let foot_before = joints[11];
        f.body.hit_joint_impulse(joints[2], Vec3::new(2.4, 0.0, 0.0), true);
        for _ in 0..6 {
            f.body.advance(0.01, |_| Some(0.));
        }
        let head_disp = (f.body.joints()[2] - head_before).length();
        let foot_disp = (f.body.joints()[11] - foot_before).length();
        assert!(
            head_disp > foot_disp * 1.4 && head_disp > 0.01,
            "headshot finishing jolt must move head ({head_disp}) more than foot ({foot_disp})"
        );
    }

    #[test]
    fn alive_to_dead_transition_queues_dropped_weapon_with_stagger_delay() {
        use sector0_protocol::messages::NpcFall;
        let mut world = Sector0ClientWorldState::default();
        let mut actors = Actors::default();

        // 1) Wound-clutch stagger (11 = throat clutch) drops captured rifle after 0.10..=0.16 s.
        let mut alive = entry(1, NpcPosture::Standing);
        alive.npc_id = 11;
        alive.weapon_visual_id = NPC_WEAPON_VISUAL_AK12;
        send(&mut world, alive);
        actors.sync(&world, 0.016, |_| true);

        let mut dead_clutch = entry(2, NpcPosture::DeadIntact);
        dead_clutch.npc_id = 11;
        dead_clutch.weapon_visual_id = 0; // Server clears weapon on death.
        dead_clutch.fall = Some(NpcFall {
            generation: 1,
            age_ms: 0,
            stagger: Some(11),
        });
        send(&mut world, dead_clutch);
        actors.sync(&world, 0.016, |_| true);
        let (wid, _, _, _, delay_s, _) = actors
            .live
            .get_mut(&11)
            .unwrap()
            .pending_weapon_drop
            .take()
            .expect("alive->dead transition must queue dropped weapon");
        assert_eq!(wid, "ak12_2023");
        assert!(
            (0.10..=0.16).contains(&delay_s),
            "wound-clutch stagger must delay release 0.10..=0.16s, got {delay_s}"
        );

        // 2) Instant CNS / non-stagger death drops weapon immediately (delay_s == 0.0).
        let mut alive2 = entry(1, NpcPosture::Standing);
        alive2.npc_id = 12;
        alive2.weapon_visual_id = NPC_WEAPON_VISUAL_M4A1;
        send(&mut world, alive2);
        actors.sync(&world, 0.016, |_| true);

        let mut dead_cns = entry(2, NpcPosture::DeadIntact);
        dead_cns.npc_id = 12;
        dead_cns.weapon_visual_id = 0;
        dead_cns.fall = Some(NpcFall {
            generation: 1,
            age_ms: 0,
            stagger: None,
        });
        send(&mut world, dead_cns);
        actors.sync(&world, 0.016, |_| true);
        let (wid2, _, _, _, delay2, _) = actors
            .live
            .get_mut(&12)
            .unwrap()
            .pending_weapon_drop
            .take()
            .expect("CNS death must queue dropped weapon");
        assert_eq!(wid2, "m4a1_block2");
        assert_eq!(delay2, 0.0);

        // 3) Standing -> Downed drops rifle immediately; later Downed -> DeadIntact (even with
        // age_ms >= 600) must NOT drop a duplicate rifle.
        let mut alive3 = entry(1, NpcPosture::Standing);
        alive3.npc_id = 13;
        alive3.weapon_visual_id = NPC_WEAPON_VISUAL_AK12;
        send(&mut world, alive3);
        actors.sync(&world, 0.016, |_| true);

        let mut downed3 = entry(2, NpcPosture::KnockedDown);
        downed3.npc_id = 13;
        downed3.ai_flags = NPC_AI_FLAG_DOWNED;
        downed3.weapon_visual_id = NPC_WEAPON_VISUAL_AK12;
        downed3.fall = Some(NpcFall {
            generation: 1,
            age_ms: 0,
            stagger: Some(14),
        });
        send(&mut world, downed3);
        actors.sync(&world, 0.016, |_| true);
        let (wid3, _, _, _, _, _) = actors
            .live
            .get_mut(&13)
            .unwrap()
            .pending_weapon_drop
            .take()
            .expect("standing->downed must drop held rifle immediately");
        assert_eq!(wid3, "ak12_2023");

        let mut dead3 = entry(3, NpcPosture::DeadIntact);
        dead3.npc_id = 13;
        dead3.weapon_visual_id = 0;
        dead3.fall = Some(NpcFall {
            generation: 1,
            age_ms: 2500,
            stagger: Some(14),
        });
        send(&mut world, dead3);
        actors.sync(&world, 0.016, |_| true);
        assert!(
            actors.live.get_mut(&13).unwrap().pending_weapon_drop.is_none(),
            "downed->dead must not spawn a duplicate dropped weapon"
        );
    }

    #[test]
    fn single_bullet_impact_and_sync_applies_localized_corpse_impulse_once() {
        use sector0_protocol::messages::{NpcFall, WeaponBulletImpactMsg};

        let floor = [terrain::Solid::new(
            Vec3::new(-6., -1., -6.),
            Vec3::new(6., 0., 6.),
        )];
        let mut world = Sector0ClientWorldState::default();
        let mut actors = Actors::default();
        let mut dead = entry(1, NpcPosture::DeadIntact);
        dead.fall = Some(NpcFall {
            generation: 1,
            age_ms: 0,
            stagger: None,
        });
        dead.impulse = [1.8, 0.0, 0.0];
        send(&mut world, dead);
        actors.sync(&world, 0.016, |_| true);

        let f = actors.live.get_mut(&7).unwrap().fall.as_mut().unwrap();
        for _ in 0..500 {
            f.body.advance_on(0.01, &floor);
        }
        assert!(f.body.settled(), "corpse must settle before follow-up shot");
        let before_joints = f.body.joints();
        let head_local = before_joints[2];
        let actor_pos = actors.live[&7].pos;
        let head_world = actor_pos + head_local.as_dvec3();

        // Identical reference corpse driven by exactly ONE localized hit_joint_impulse.
        let mut ref_world = Sector0ClientWorldState::default();
        let mut ref_actors = Actors::default();
        send(&mut ref_world, dead);
        ref_actors.sync(&ref_world, 0.016, |_| true);
        let ref_body = &mut ref_actors
            .live
            .get_mut(&7)
            .unwrap()
            .fall
            .as_mut()
            .unwrap()
            .body;
        for _ in 0..500 {
            ref_body.advance_on(0.01, &floor);
        }
        assert_eq!(ref_body.joints(), before_joints);
        let server_impulse = Vec3::new(2.2, 0.8, 0.0);
        ref_body.hit_joint_impulse(head_local, server_impulse, false);

        // 1) WeaponBulletImpact alone records last_hit_local without applying any impulse.
        let imp_msg = WeaponBulletImpactMsg {
            pos: head_world.to_array(),
            normal: [-1.0, 0.0, 0.0],
            material_class: 8,
            ammo_id: 1,
            penetrated: true,
            exit_pos: Some((head_world + DVec3::new(0.3, 0.0, 0.0)).to_array()),
            break_block: false,
        };
        actors.record_bullet_impact(&imp_msg);
        assert_eq!(
            actors.live[&7].last_hit_local.map(|(_, z)| z),
            Some(ProtoBodyZone::Head),
            "impact near lying head must record localized Head hit"
        );
        assert!(
            actors.live[&7].fall.as_ref().unwrap().body.settled(),
            "WeaponBulletImpact alone must not apply a duplicate hit impulse"
        );

        // 2) Same-frame WeaponBulletImpact + server RagdollNpcBatch via sync_with_events
        //    consumes last_hit_local and applies ONE localized hit_joint_impulse.
        actors.live.get_mut(&7).unwrap().last_hit_local = None;
        let mut shot = dead;
        shot.event_seq = 2;
        shot.impulse = server_impulse.to_array();
        send(&mut world, shot);
        actors.sync_with_events(
            [&ServerMessage::WeaponBulletImpact(imp_msg)],
            &world,
            0.016,
            |_| true,
        );
        assert!(
            actors.live[&7].last_hit_local.is_none(),
            "actors.sync must consume recorded last_hit_local"
        );
        let body = &mut actors.live.get_mut(&7).unwrap().fall.as_mut().unwrap().body;
        assert!(!body.settled(), "server impulse must wake settled corpse");

        let mut max_head_dy = 0.0_f32;
        let mut max_pelvis_dy = 0.0_f32;
        let mut max_head_move = 0.0_f32;
        let mut max_foot_move = 0.0_f32;
        for _ in 0..12 {
            body.advance_on(0.01, &floor);
            ref_body.advance_on(0.01, &floor);
            let j = body.joints();
            let rj = ref_body.joints();
            for (i, (actual, expected)) in j.iter().zip(rj.iter()).enumerate() {
                assert!(
                    actual.distance(*expected) < 1e-5,
                    "joint {i} diverged from single-impulse reference: actual={actual:?}, ref={expected:?}",
                );
            }
            max_head_dy = max_head_dy.max(j[2].y - before_joints[2].y);
            max_pelvis_dy = max_pelvis_dy.max(j[0].y - before_joints[0].y);
            max_head_move = max_head_move.max(j[2].distance(before_joints[2]));
            max_foot_move = max_foot_move.max(j[11].distance(before_joints[11]));
        }
        assert!(
            max_head_move > 0.01 && max_head_move > max_foot_move * 1.5,
            "localized head hit must displace head ({max_head_move}) far more than foot ({max_foot_move})"
        );
        assert!(
            max_pelvis_dy < 0.05 && max_head_dy < 0.12,
            "deduplicated corpse hit must stay grounded: pelvis_dy={max_pelvis_dy}, head_dy={max_head_dy}"
        );
    }
}
