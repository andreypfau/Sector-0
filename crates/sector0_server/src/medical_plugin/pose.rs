//! Server-side avatar samples for active treatments. The frames are relative
//! to the feet and already include yaw. They do not replace movement bounds.
pub(super) mod moving;
mod patient;
use super::{MedicalRuntimeState, TickBrokenBlocks};
use crate::weapon_plugin::PlayerStanceServerState;
use bevy_ecs::prelude::{Entity, Query, Res, ResMut, Resource, Single, With};
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_engine_player::player_network_id;
use mcrs_minecraft_engine_world::{
    entity::{physics::Transform, player::Player},
    session::Owner,
    world::{dimension::Dimension, storage::view::WorldView},
};
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::BlockPos;
use sector0_medical::body_pose::{
    BaseMotion, Frames, TimedTreatment, TreatmentMotion, front_obstruction,
};
use sector0_weapons::PlayerStance;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug)]
pub struct TreatmentFrame {
    session: u32,
    tick: u32,
    crouch_target: f32,
    stop: Option<u32>,
    task: TimedTreatment,
    patient: Option<u32>,
    face: Option<glam::Mat4>,
    pub feet: glam::DVec3,
    pub base: BaseMotion,
    pub motion: TreatmentMotion,
}
impl TreatmentFrame {
    fn release(&self, now: u32) -> Option<(TimedTreatment, u32)> {
        let stop = self.stop.unwrap_or(now);
        (self.tick.wrapping_add(1) == now && self.task.sample(now, 0., Some(stop)).weight > 0.)
            .then_some((self.task, stop))
    }

    fn at(
        feet: glam::DVec3,
        yaw_deg: f32,
        pitch_deg: f32,
        stance: PlayerStance,
        task: TimedTreatment,
        tick: u32,
        solid: impl Fn(i32, i32, i32) -> bool,
    ) -> Self {
        let yaw = std::f32::consts::PI - yaw_deg.to_radians();
        let base = BaseMotion {
            yaw,
            pitch: -pitch_deg.to_radians(),
            crouch: f32::from(stance == PlayerStance::Crouching),
            prone: f32::from(stance == PlayerStance::Prone),
            wall: front_obstruction(feet, yaw, &solid),
            space: sector0_medical::body_pose::BodySpace::sample(feet, yaw, solid),
            ..Default::default()
        };
        Self {
            session: 0,
            stop: None,
            task,
            patient: None,
            face: None,
            tick,
            crouch_target: base.crouch,
            feet,
            base,
            motion: task.sample(tick, 0., None),
        }
    }
    pub fn frames(self, slim: bool) -> Frames {
        BaseMotion { slim, ..self.base }.solve_with_patient(Some(self.motion), self.face)
    }
}

/// Logical dimensions own independent simulation clocks and entity lists.
#[derive(Resource, Default)]
pub struct TreatmentBodies {
    pub tick: u32,
    players: HashMap<u32, (TreatmentFrame, Frames)>,
    falls: patient::Falls,
    travel: HashMap<u32, moving::Track>,
}

impl TreatmentBodies {
    fn store(&mut self, actor: u32, session: u32, mut frame: TreatmentFrame) -> TreatmentFrame {
        frame.session = session;
        frame.tick = self.tick;
        if let Some((prev, _)) = self.players.get(&actor)
            && prev.session == session
            && prev.tick.wrapping_add(1) == self.tick
        {
            // The clients approach the target at the same rate. A stance packet
            // received within this step represents half a tick on average.
            let dt = if prev.crouch_target == frame.crouch_target {
                0.05_f32
            } else {
                0.025
            };
            frame.base.crouch = frame.crouch_target
                + (prev.base.crouch - frame.crouch_target)
                    * (-sector0_medical::body_pose::TREATMENT_CROUCH_RATE * dt).exp();
        }
        // The standard skin defines the interaction surface for both arm widths.
        self.players.insert(actor, (frame, frame.frames(false)));
        frame
    }
}

pub(crate) fn avatar_contact(
    bodies: Option<&TreatmentBodies>,
    actor: u32,
    feet: glam::DVec3,
    start: glam::DVec3,
    end: glam::DVec3,
    rest: impl FnOnce() -> Option<f64>,
) -> Option<(f64, Option<sector0_medical::AnatomicalHit>)> {
    // Each dimension publishes a complete pose once per simulation tick.
    // The world movement envelope remains untouched. A miss in an active
    // pose must not be re-tested against the stationary avatar.
    let Some((anchor, skin)) = bodies.and_then(|b| {
        b.players
            .get(&actor)
            .filter(|(f, _)| f.tick == b.tick)
            .map(|(f, skin)| (f.feet, skin))
            .or_else(|| {
                let t = b.travel.get(&actor)?;
                (t.last.tick == b.tick).then_some((glam::DVec3::from_array(t.last.feet), &t.body))
            })
    }) else {
        return rest().map(|t| (t, None));
    };
    if anchor.distance_squared(feet) > 4. {
        return rest().map(|t| (t, None));
    }
    let from = start - feet;
    let to = end - feet;
    let nearest = from.min(to);
    let farthest = from.max(to);
    if nearest.max_element() > 3. || farthest.min_element() < -3. {
        return None;
    }
    // Keep the large world offset out of the f32 skin calculation.
    let (t, hit) =
        sector0_medical::body_pose::skin_contact(skin, false, from.as_vec3(), to.as_vec3())?;
    Some((f64::from(t), Some(hit)))
}

/// Raycast against the server's exact posed ragdoll skin for a dead NPC (`is_player = false`)
/// or `PlayerCorpseEntity` (`is_player = true`).
/// Returns `None` if no posed ragdoll exists (caller should fall back to OBB),
/// `Some(None)` if the ray missed the posed ragdoll, or `Some(Some((t, hit)))` on exact anatomical contact.
pub(crate) fn corpse_contact(
    bodies: Option<&TreatmentBodies>,
    is_player: bool,
    id: u32,
    feet: glam::DVec3,
    start: glam::DVec3,
    end: glam::DVec3,
) -> Option<Option<(f64, sector0_medical::AnatomicalHit)>> {
    let (anchor, skin) = bodies?.falls.corpse_frames(is_player, id)?;
    if anchor.distance_squared(feet) > 4.0 {
        return None;
    }
    let from = start - anchor;
    let to = end - anchor;
    let nearest = from.min(to);
    let farthest = from.max(to);
    // Compute the actual AABB of the posed ragdoll frames instead of a fixed +-3.5 m box so
    // blast-flung corpses (e.g. Shahed 45 kg shockwave) remain 100% shootable wherever they land.
    let mut lo = glam::Vec3::splat(f32::INFINITY);
    let mut hi = glam::Vec3::splat(f32::NEG_INFINITY);
    for m in skin {
        let p = m.w_axis.truncate();
        if p.is_finite() {
            lo = lo.min(p);
            hi = hi.max(p);
        }
    }
    if !lo.is_finite() || !hi.is_finite() {
        return None;
    }
    let lo_d = (lo - glam::Vec3::splat(0.75)).as_dvec3();
    let hi_d = (hi + glam::Vec3::splat(0.75)).as_dvec3();
    if nearest.x > hi_d.x
        || nearest.y > hi_d.y
        || nearest.z > hi_d.z
        || farthest.x < lo_d.x
        || farthest.y < lo_d.y
        || farthest.z < lo_d.z
    {
        return Some(None);
    }
    Some(
        sector0_medical::body_pose::skin_contact(skin, false, from.as_vec3(), to.as_vec3())
            .map(|(t, hit)| (f64::from(t), hit)),
    )
}

type PosePlayers<'w, 's> = Query<
    'w,
    's,
    (
        &'static Owner,
        &'static Transform,
        Option<&'static PlayerStanceServerState>,
        &'static super::PlayerMedical,
        &'static super::PlayerPostureState,
    ),
    With<Player>,
>;

#[allow(clippy::too_many_arguments)]
pub(super) fn sample(
    runtime: Res<MedicalRuntimeState>,
    mut bodies: ResMut<TreatmentBodies>,
    dimension: Single<Entity, With<Dimension>>,
    world: WorldView,
    blocks: Option<Res<Blocks>>,
    broken: Res<TickBrokenBlocks>,
    players: PosePlayers<'_, '_>,
    npcs: Query<&crate::npc_plugin::RagdollNpc>,
    corpses: Query<&super::PlayerCorpseEntity>,
    subscribed: Query<(&Owner, &Transform), With<crate::net_bridge::AidSubscriber>>,
    mut packets: bevy_ecs::message::MessageWriter<
        mcrs_minecraft_engine_shared::OutboundPlayerPacket,
    >,
) {
    let tick = runtime.sync_tick;
    bodies.tick = tick;
    let view = world.get(*dimension);
    let terrain = view.as_ref().zip(blocks.as_deref());
    let state = &mut *bodies;
    state.falls.update(
        tick,
        &players,
        &state.players,
        terrain,
        &broken,
    );
    for npc in &npcs {
        if !npc.is_dead() {
            continue;
        }
        let s0_yaw = std::f32::consts::PI + npc.yaw_rad;
        let (generation, stagger) = npc.fall.map_or((0, None), |f| (f.generation, f.stagger));
        let prone = npc.posture == sector0_protocol::messages::NpcPosture::DeadCrushed;
        state.falls.step_corpse(
            tick,
            false,
            npc.npc_id,
            generation,
            u32::from(npc.event_seq),
            npc.pos,
            s0_yaw,
            prone,
            if prone { None } else { stagger },
            npc.impulse,
            terrain,
            &broken,
        );
    }
    for corpse in &corpses {
        if (corpse.destroyed_zones_mask & crate::npc_plugin::ZONE_BIT_OBLITERATED) != 0 {
            continue;
        }
        let (s0_yaw, prone, stagger, imp) = corpse.birth.as_ref().map_or_else(
            || (corpse.lean_dir_rad + std::f32::consts::PI, false, None, glam::Vec3::ZERO),
            |b| {
                let (y, pr, st) = b.binding.as_ref().map_or(
                    (corpse.lean_dir_rad + std::f32::consts::PI, false, None),
                    |bind| (bind.yaw_rad, bind.prone, bind.stagger),
                );
                (y, pr, st, glam::Vec3::from_array(b.impulse))
            },
        );
        state.falls.step_corpse(
            tick,
            true,
            corpse.corpse_id,
            1,
            u32::from(corpse.event_seq),
            glam::DVec3::new(corpse.pos.x, corpse.pos.y, corpse.pos.z),
            s0_yaw,
            prone,
            if prone { None } else { stagger },
            imp,
            terrain,
            &broken,
        );
    }
    state.falls.prune_corpses(tick);
    if runtime.holds.is_empty() && bodies.players.is_empty() {
        return;
    }
    let obstacle = |feet_y: f64, x, y, z| {
        view.as_ref().zip(blocks.as_deref()).is_some_and(|(v, b)| {
            !broken.0.contains(&[x, y, z])
                && v.block(BlockPos::new(x, y, z)).is_ok_and(|id| {
                    let shapes = b.0.shape(b.0.state(id).collision_shape);
                    sector0_medical::body_pose::above_support(
                        feet_y,
                        y,
                        shapes.iter().map(|b| b.max.y),
                    )
                })
        })
    };
    let poses: HashMap<_, _> = players
        .iter()
        .filter_map(|(owner, tf, stance, medical, posture)| {
            let feet = glam::DVec3::from_array(tf.translation.to_array());
            let yaw = tf.rotation.yaw();
            let pitch = tf.rotation.pitch();
            if !feet.is_finite() || !yaw.is_finite() || !pitch.is_finite() {
                return None;
            }
            let stance = stance.map_or(PlayerStance::Standing, |s| s.controller.current);
            let mobile = medical.0.life_state == sector0_medical::LifeState::Alive
                && !posture.is_immobilized();
            Some((
                player_network_id(owner.0) as u32,
                (feet, yaw, pitch, stance, mobile),
            ))
        })
        .collect();
    for (&actor, &(feet, yaw, pitch, stance, mobile)) in &poses {
        if !mobile {
            continue;
        }
        let (session, task, patient, stop) = if let Some(h) = runtime.holds.get(&actor) {
            let Some(task) = h.session.timed_treatment() else {
                continue;
            };
            let patient = match h.session.target {
                sector0_medical::TargetRef::AllyPlayer(id) => Some(id),
                _ => None,
            };
            (h.session.session_id, task, patient, None)
        } else {
            // Release only an already visible session. A late join or an
            // interruption by a fall must never spawn a new hand animation.
            let Some((prev, _)) = bodies.players.get(&actor) else {
                continue;
            };
            let Some((task, stop)) = prev.release(tick) else {
                continue;
            };
            if prev.feet.distance_squared(feet) > 4. {
                continue;
            }
            (prev.session, task, prev.patient, Some(stop))
        };
        let mut frame = TreatmentFrame::at(feet, yaw, pitch, stance, task, tick, |x, y, z| {
            obstacle(feet.y, x, y, z)
        });
        frame.patient = patient;
        frame.stop = stop;
        frame.motion = task.sample(tick, 0., stop);
        if frame.motion.assists_player()
            && let Some(id) = patient
            && let Some(&(pos, yaw, pitch, stance, awake)) = poses.get(&id)
        {
            if let Some(skin) = bodies.falls.frames(id) {
                frame.face = frame
                    .motion
                    .patient_face(&skin, pos - feet, frame.base.yaw, 0.);
            } else if awake {
                // Simultaneous treatments must not depend on query iteration order.
                let base = TreatmentFrame::at(pos, yaw, pitch, stance, task, tick, |x, y, z| {
                    obstacle(pos.y, x, y, z)
                })
                .base;
                let body = BaseMotion { yaw: 0., ..base }.solve(None);
                frame.face = frame
                    .motion
                    .patient_face(&body, pos - feet, frame.base.yaw, base.yaw);
            }
        }
        // Send only the sampled helper-local contact, never a client-supplied
        // target. No packets for self-care, released holds or legacy clients.
        if stop.is_none()
            && let (Some(patient), Some(face)) = (patient, frame.face)
            && let Some(&(pos, ..)) = poses.get(&patient)
            && !subscribed.is_empty()
        {
            let frame = sector0_protocol::aid_pose::AidPose {
                actor,
                patient,
                session,
                elapsed: task.elapsed_ticks(tick),
                surface: face.w_axis.truncate().to_array(),
                rotation: glam::Quat::from_mat4(&face).normalize().to_array(),
                feet_delta: (pos - feet).as_vec3().to_array(),
            };
            let nearby = subscribed.iter().filter_map(|(owner, tf)| {
                let p = glam::DVec3::from_array(tf.translation.to_array());
                (p.distance_squared(feet) <= super::PEER_VISUAL_RANGE_M.powi(2)).then_some(owner.0)
            });
            crate::net_bridge::broadcast_aid(&mut packets, nearby, frame);
        }
        let _sampled = bodies.store(actor, session, frame);
        #[cfg(debug_assertions)]
        if std::env::var("SECTOR0_QA_POSE").as_deref() == Ok("1") {
            // Trace both skin widths. The skin is presentation metadata
            // and cannot be selected by the player to change gameplay.
            use std::io::Write;
            let frame = _sampled;
            let points = |slim| {
                frame
                    .frames(slim)
                    .map(|m| (feet + m.w_axis.truncate().as_dvec3()).to_array())
            };
            let data = serde_json::json!({"actor":actor,"session":session, "weight":frame.motion.weight, "patient":frame.patient, "progress":frame.motion.progress,
                "tick":tick,"start":task.started_tick,"elapsed":task.elapsed_ticks(tick),
                "face":frame.face.map(|f| f.to_cols_array()),"duration":task.duration_ticks,"stance":stance.wire_tag(),"wall":frame.base.wall,
                "standard":points(false),"slim":points(true)});
            let label = if stop.is_some() {
                "S0_RELEASE"
            } else {
                "S0_POSE"
            };
            let _ = writeln!(std::io::stdout().lock(), "{label} {data}");
        }
    }
    bodies.players.retain(|_, (frame, _)| frame.tick == tick);
}

#[cfg(test)]
mod tests {
    use super::*;
    use sector0_medical::{BodyZone, MedItemKind};
    #[test]
    fn use_current_skin_instead_of_rest_bounds_and_expire_it() {
        let task = TimedTreatment {
            started_tick: 10,
            duration_ticks: 60,
            item: MedItemKind::AsepticBandage,
            zone: BodyZone::LeftArm,
            other: false,
        };
        let mut bodies = TreatmentBodies {
            tick: 40,
            ..Default::default()
        };
        let feet = glam::DVec3::new(1_000_000.6, -60., -1_000_000.25);
        let frame =
            TreatmentFrame::at(feet, 0., 0., PlayerStance::Prone, task, 40, |_, _, _| false);
        bodies.store(8, 2, frame);
        let test = |b: &TreatmentBodies, id, point: glam::DVec3| {
            avatar_contact(Some(b), id, feet, point - glam::DVec3::X, point, || {
                Some(0.7)
            })
        };
        let high = feet + glam::DVec3::Y * 1.6;
        assert!(test(&bodies, 8, high).is_none());
        let frames = frame.frames(false);
        let face = feet + (frames[0].w_axis + frames[1].w_axis).truncate().as_dvec3() * 0.5;
        let (distance, hit) = test(&bodies, 8, face).expect("animated surface");
        assert!((0.3..1.).contains(&distance));
        assert_eq!(hit.expect("zone").zone, BodyZone::Head);
        assert_eq!(test(&bodies, 9, high), Some((0.7, None)));
        bodies.tick += 1;
        assert_eq!(test(&bodies, 8, high), Some((0.7, None)));
    }

    #[test]
    fn release_tracks_the_cancelled_phase_for_210_ms_across_tick_wrap() {
        let task = TimedTreatment {
            started_tick: u32::MAX - 31,
            duration_ticks: 60,
            item: MedItemKind::AsepticBandage,
            zone: BodyZone::RightArm,
            other: false,
        };
        let at = |tick| {
            TreatmentFrame::at(
                glam::DVec3::ZERO,
                0.,
                0.,
                PlayerStance::Standing,
                task,
                tick,
                |_, _, _| false,
            )
        };
        let mut frame = at(u32::MAX - 2);
        assert!(frame.release(1).is_none());
        for age in 0..5 {
            let tick = (u32::MAX - 1).wrapping_add(age);
            let (action, stop) = frame.release(tick).expect("still blending");
            frame = at(tick);
            frame.stop = Some(stop);
            frame.motion = action.sample(tick, 0., Some(stop));
            assert_eq!(frame.motion.progress, 0.5);
            assert!((frame.motion.weight - (1. - age as f32 / 4.2)).abs() < 0.00001);
        }
        assert!(frame.release(3).is_none());
    }

    #[test]
    fn stance_change_blends_for_same_session_only() {
        let task = TimedTreatment {
            started_tick: 10,
            duration_ticks: 61,
            item: MedItemKind::AsepticBandage,
            zone: BodyZone::RightLeg,
            other: false,
        };
        let sample = |tick, stance| {
            TreatmentFrame::at(glam::DVec3::ZERO, 0., 0., stance, task, tick, |_, _, _| {
                false
            })
        };
        let mut bodies = TreatmentBodies::default();
        bodies.tick = 10;
        bodies.store(1, 7, sample(10, PlayerStance::Standing));
        bodies.tick = 11;
        let first = bodies.store(1, 7, sample(11, PlayerStance::Crouching));
        assert!((0.17..0.19).contains(&first.base.crouch));
        bodies.tick = 12;
        let next = bodies.store(1, 7, sample(12, PlayerStance::Crouching));
        assert!((0.44..0.46).contains(&next.base.crouch));
        bodies.tick = 13;
        let back = bodies.store(1, 7, sample(13, PlayerStance::Standing));
        assert!(back.base.crouch > 0. && back.base.crouch < next.base.crouch);
        bodies.tick = 14;
        assert_eq!(
            bodies
                .store(1, 8, sample(14, PlayerStance::Standing))
                .base
                .crouch,
            0.
        );
        bodies.tick = 16;
        assert_eq!(
            bodies
                .store(1, 8, sample(16, PlayerStance::Crouching))
                .base
                .crouch,
            1.
        );
    }

    #[test]
    fn authoritative_pose_follows_only_server_ticks_and_uses_the_wall_probe() {
        let task = TimedTreatment {
            started_tick: 100,
            duration_ticks: 60,
            item: MedItemKind::AsepticBandage,
            zone: BodyZone::RightLeg,
            other: false,
        };
        let eye = glam::DVec3::new(0.5, -60., 24.62);
        let sample = |tick, blocked| {
            TreatmentFrame::at(
                eye,
                0.,
                0.,
                PlayerStance::Standing,
                task,
                tick,
                |_, y, z| blocked && y >= -60 && z == 25,
            )
        };
        let open = sample(130, false);
        let tucked = sample(130, true);
        assert_eq!(open.motion.progress, 0.5);
        assert_eq!(open.base.wall, 0.);
        assert_eq!(tucked.base.wall, 1.);
        assert_eq!(open.feet, tucked.feet);
        let f = open.frames(false);
        let w = tucked.frames(false);
        assert!(f[2].w_axis.z > w[2].w_axis.z + 0.25);
        assert!(
            f[7].w_axis
                .distance(sample(100, false).frames(false)[7].w_axis)
                > 0.3
        );
        assert!(w.iter().all(|m| m.is_finite()));
        assert!(tucked.frames(true)[5].w_axis.distance(w[5].w_axis) > 0.02);
    }
}
