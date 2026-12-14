//! Interpolate two consecutive server contact samples on their own time axis.
//! Gameplay still belongs to MedicalHoldSync. A sample cannot create a hold.
use super::*;
use sector0_protocol::aid_pose::{AidPose, SUBSCRIBE};

pub(super) const CHANNEL: ResourceLocation<'static> = rl!("sector0:aid_pose_v1");

#[derive(Component)]
pub(super) struct Subscribe;

pub(super) fn subscribe(
    mut clients: Query<(Entity, &mut ClientConnection, &ConnectionState), With<Subscribe>>,
    mut commands: Commands,
) {
    for (entity, mut conn, state) in &mut clients {
        if *state != ConnectionState::Game {
            continue;
        }
        let payload = common::serverbound::Payload::Raw(common::serverbound::CustomPayload {
            channel: CHANNEL,
            data: Bounded(RawBytes(SUBSCRIBE)),
        });
        if conn
            .write_packet_fallible(&ServerboundCustomPayload(payload))
            .is_ok()
        {
            commands.entity(entity).remove::<Subscribe>();
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Sample {
    packet: AidPose,
    received_ns: i64,
}

#[derive(Debug, Default, Clone, Copy)]
pub(super) struct Track {
    previous: Option<Sample>,
    current: Option<Sample>,
}

pub(crate) struct Contact {
    pub face: glam::Mat4,
    pub step: sector0_medical::body_pose::PatientStep,
    pub feet_delta: DVec3,
    pub elapsed: f32,
}
impl Sector0ClientWorldState {
    pub(super) fn receive_aid(&mut self, packet: AidPose, now: i64) {
        let Some(t) = self.medical_timelines.get_mut(&packet.actor) else {
            return;
        };
        let m = &t.sync;
        if t.stopped.is_some()
            || m.target_kind != 1
            || packet.patient != m.target_id
            || packet.session != m.session_id
            || packet.elapsed > m.duration_ticks
            || packet.elapsed.abs_diff(m.elapsed_ticks) > 2
            || t.contact
                .current
                .is_some_and(|p| p.packet.elapsed >= packet.elapsed)
        {
            return;
        }
        let next = Sample {
            packet,
            received_ns: now,
        };
        t.contact.previous = t.contact.current.filter(|p| {
            p.packet.elapsed.checked_add(1) == Some(packet.elapsed)
                && now.saturating_sub(p.received_ns) <= SERVER_TICK_NS * 4
        });
        t.contact.current = Some(next);
    }

    // A long frame can cross the stale-packet deadline between animation
    // and extraction. Use the same timestamp for the arm and its target.
    pub(crate) fn assisted_pose_at(
        &self,
        id: u32,
        at: i64,
        phase: f32,
    ) -> Option<(u32, Option<Contact>)> {
        let sync = self
            .sample_medical_pose(id, at)
            .filter(|s| s.target_kind == 1)?;
        let elapsed = phase * f32::from(sync.duration_ticks);
        Some((sync.target_id, self.sample_contact(id, at, Some(elapsed))))
    }

    pub(super) fn contact_at(&self, id: u32, now: i64) -> Option<Contact> {
        self.sample_contact(id, now, None)
    }

    fn sample_contact(&self, id: u32, now: i64, phase: Option<f32>) -> Option<Contact> {
        let t = self.medical_timelines.get(&id)?;
        let current = t.contact.current?;
        let at = t.stopped.map_or(now, |s| s.at);
        let age = at.saturating_sub(current.received_ns).max(0);
        if age > SERVER_TICK_NS * 4 || now.saturating_sub(at) > SERVER_TICK_NS * 5 {
            return None;
        }
        let a = t.contact.previous.unwrap_or(current).packet;
        let b = current.packet;
        // Extraction can take most of a server tick. When drawing the arm,
        // reuse the phase it was built for instead of advancing the patient.
        let alpha = match phase {
            Some(elapsed) if a.elapsed != b.elapsed => {
                (elapsed - f32::from(a.elapsed)).clamp(0., 1.)
            }
            _ => (age as f32 / SERVER_TICK_NS as f32).min(1.),
        };
        let rot = |p: AidPose| Quat::from_array(p.rotation).normalize();
        let delta = |p: AidPose| Vec3::from_array(p.feet_delta).as_dvec3();
        let pos = |p: AidPose| Vec3::from_array(p.surface);
        Some(Contact {
            face: glam::Mat4::from_rotation_translation(
                rot(a).slerp(rot(b), alpha),
                pos(a).lerp(pos(b), alpha),
            ),
            step: sector0_medical::body_pose::PatientStep {
                travel: pos(b) - pos(a),
                fraction: alpha,
            },
            feet_delta: delta(a).lerp(delta(b), f64::from(alpha)),
            elapsed: f32::from(a.elapsed) + alpha * f32::from(b.elapsed - a.elapsed),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn message() -> sector0_protocol::MedicalHoldSyncMsg {
        sector0_protocol::MedicalHoldSyncMsg {
            entity_id: 21,
            session_id: 42,
            request_id: 6,
            status: 0,
            target_kind: 1,
            target_id: 4,
            zone: sector0_protocol::BodyZone::RightLeg,
            elapsed_ticks: 20,
            duration_ticks: 60,
            steps: 4,
            item_id: "aseptic_bandage".into(),
        }
    }
    fn sample(tick: u16, x: f32) -> AidPose {
        AidPose {
            actor: 21,
            patient: 4,
            session: 42,
            elapsed: tick,
            surface: [x, 1., -0.8],
            rotation: [0., 0., 0., 1.],
            feet_delta: [-x, 0., 1.],
        }
    }
    #[test]
    fn step_interpolates_in_the_same_frame_as_pose_and_freezes_on_release() {
        let t = SERVER_TICK_NS;
        let mut world = Sector0ClientWorldState::default();
        let mut m = message();
        world.update_medical_hold(&m, 0);
        world.receive_aid(sample(20, 0.), 0);
        world.receive_aid(sample(21, 0.2), t);
        m.elapsed_ticks = 22;
        world.update_medical_hold(&m, 2 * t);
        world.receive_aid(sample(22, 0.4), 2 * t);
        let at = 2 * t + t / 2;
        let c = world.contact_at(21, at).unwrap();
        assert!((c.elapsed - 21.5).abs() < 0.001);
        assert!((c.face.w_axis.x - 0.3).abs() < 0.001 && (c.feet_delta.x + 0.3).abs() < 0.001);
        assert!(
            (world.sample_medical_pose(21, at).unwrap().progress_01 * 60. - c.elapsed).abs()
                < 0.001
        );
        m.status = 2;
        world.update_medical_hold(&m, at);
        world.receive_aid(sample(23, 1.), 3 * t);
        assert_eq!(world.contact_at(21, 3 * t).unwrap().face, c.face);
        assert_eq!(
            world.sample_medical_pose(21, 3 * t).unwrap().progress_01,
            c.elapsed / 60.
        );
        assert!(world.sample_medical_pose(21, 10 * t).is_none());
    }
    #[test]
    fn drawing_late_uses_the_phase_already_extracted_for_the_arm() {
        let mut world = Sector0ClientWorldState::default();
        let now = monotonic_now_ns();
        world.update_medical_hold(&message(), now - SERVER_TICK_NS * 2);
        world.receive_aid(sample(20, 0.), now - SERVER_TICK_NS * 2);
        world.receive_aid(sample(21, 0.2), now - SERVER_TICK_NS);
        let (_, contact) = world.assisted_pose_at(21, now, 20.25 / 60.).unwrap();
        let c = contact.unwrap();
        assert!((c.face.w_axis.x - 0.05).abs() < 0.001);
        assert!((c.step.travel.x - 0.2).abs() < 0.001);
        assert!((c.step.fraction - 0.25).abs() < 0.001);
        assert!((c.feet_delta.x + 0.05).abs() < 0.001);
    }

    #[test]
    fn frame_that_stalls_between_animation_and_draw_keeps_its_patient() {
        let mut world = Sector0ClientWorldState::default();
        let now = monotonic_now_ns();
        let at = now - 1_320_000_000;
        world.update_medical_hold(&message(), at - SERVER_TICK_NS);
        world.receive_aid(sample(20, 0.), at - SERVER_TICK_NS);
        world.receive_aid(sample(21, 0.2), at - SERVER_TICK_NS / 4);
        let phase = world.sample_medical_pose(21, at).unwrap().progress_01;
        assert!(world.medical_pose(21).is_none());
        let (target, contact) = world.assisted_pose_at(21, at, phase).unwrap();
        assert_eq!(target, 4);
        assert!((contact.unwrap().face.w_axis.x - 0.05).abs() < 0.0001);
        assert!(world.assisted_pose_at(21, now, phase).is_none());
    }

    #[test]
    fn unmatched_duplicate_and_old_frames_never_take_control() {
        let mut w = Sector0ClientWorldState::default();
        let mut m = message();
        w.receive_aid(sample(20, 1.), 0);
        assert!(w.medical_timelines.is_empty());
        w.update_medical_hold(&m, 0);
        let p = sample(20, 0.2);
        for bad in [
            AidPose { session: 41, ..p },
            AidPose { patient: 7, ..p },
            AidPose { actor: 99, ..p },
            sample(61, 1.),
            sample(2, 1.),
        ] {
            w.receive_aid(bad, 0);
            assert!(w.contact_at(21, 0).is_none());
        }
        w.receive_aid(p, 0);
        w.receive_aid(sample(20, 1.), 1);
        w.receive_aid(sample(19, 1.), 2);
        assert_eq!(w.contact_at(21, 3).unwrap().face.w_axis.x, 0.2);
        assert!(w.contact_at(21, SERVER_TICK_NS * 8).is_none());
        m.session_id += 1;
        w.update_medical_hold(&m, 4);
        assert!(w.contact_at(21, 5).is_none());
    }
}
