//! Apply the server's movement samples to the rendered body, never to the
//! player's movement volume or camera. Support points stay in world space.
use super::peer::Pose;
use crate::infantry::{
    item_use::{Kind, Use},
    roll::Roll,
};
use crate::protocol_bridge::motion::Sample;
use glam::{DVec3, Quat, Vec3};
use sector0_protocol::motion as wire;

#[derive(Clone, Copy, Debug)]
pub(super) struct Stamp {
    pub from: u32,
    pub tick: u32,
    pub blend: f32,
    pub action: u8,
    /// Remote rendering and the gait share a single interpolation clock.
    /// The local camera keeps its native predicted root.
    pub remote: Option<(DVec3, f32)>,
}

impl Pose {
    pub(super) fn playback(&mut self, sample: Option<Sample>, pos: DVec3, yaw: f32, local: bool) {
        let before = self.stamp.take();
        if self.treatment.is_some() || self.cab.is_some() {
            self.item = None;
            self.ledge = None;
            self.palm_side = None;
            self.roll = None;
            self.action = wire::IDLE;
            self.progress = 0.;
            return;
        }
        let Some(s) = sample else {
            return;
        };
        let m = if local {
            s.at_root(pos, yaw).packet
        } else {
            s.packet
        };
        // A release can be one packet ahead of the server. Keep the
        // locally predicted pose and report only what is actually drawn.
        if local
            && matches!(m.action, wire::MEAL | wire::WATER | wire::SYRINGE)
            && self.item.is_none()
        {
            return;
        }
        // Local roll and parkour already have zero-latency progress and world-space anchors
        // from `InfantryControlState`; never let early RTT `IDLE` or delayed server action
        // packets wipe, rewind, or replay them.
        if local
            && (self.roll.is_some()
                || self.ledge.is_some()
                || matches!(
                    m.action,
                    wire::ROLL | wire::PRONE_TURN | wire::MANTLE | wire::VAULT | wire::CLIMB
                ))
        {
            return;
        }
        let delta = DVec3::from_array(m.feet) - pos;
        if delta.length_squared() > 4. || !delta.is_finite() {
            return;
        }
        self.stamp = Some(Stamp {
            from: s.from,
            tick: m.tick,
            blend: s.blend,
            action: m.action,
            remote: (!local && !self.native_body).then(|| (DVec3::from_array(m.feet), m.yaw)),
        });
        self.phase = m.phase;
        self.steps = m.steps.map(Vec3::from_array);
        self.prone = m.prone;
        self.crouch = m.crouch;
        self.moving = m.moving;
        self.sprint = m.sprint;
        if !local {
            self.pitch = m.pitch;
        }
        // Sparse legacy heartbeats and the local camera can continue to
        // supply a stale roll after the full timeline has already stopped.
        if !matches!(m.action, wire::ROLL | wire::PRONE_TURN) {
            self.roll = None;
        }
        match m.action {
            wire::ROLL | wire::PRONE_TURN => {
                let world = Vec3::from_array(m.anchor);
                let dir = Quat::from_rotation_y(-m.heading) * world;
                self.roll = Some(Roll {
                    world,
                    prone: m.action == wire::PRONE_TURN,
                    elapsed: m.progress * Roll::DURATION,
                    side: dir.x,
                    forward: -dir.z,
                });
                self.item = None;
                self.ledge = None;
                self.palm_side = None;
                self.action = wire::IDLE;
                self.progress = 0.;
            }
            wire::MANTLE | wire::VAULT | wire::CLIMB => {
                let inv = Quat::from_rotation_y(-yaw);
                let lip = inv * (Vec3::from_array(m.anchor) + delta.as_vec3());
                // Keep the anchor through push-off, high jump apex, and landing without mid-vault drops.
                self.ledge = (lip.y > -1.25
                    && lip.y < 2.65
                    && lip.z < 2.8
                    && lip.length_squared() < 12.)
                    .then_some(lip);
                self.palm_side = Some(inv * (Quat::from_rotation_y(m.heading) * Vec3::X));
                self.item = None;
                self.roll = None;
                self.operator.held = None;
                self.action = m.action;
                self.progress = m.progress;
                self.native_body = false;
            }
            wire::MEAL | wire::WATER | wire::SYRINGE => {
                // The motion stream carries a family, PeerMedicalVisualSync carries the exact id.
                let current = self.item.map(|u| u.kind);
                let kind = match m.action {
                    wire::MEAL => current
                        .filter(|k| !k.drink() && *k != Kind::Syringe)
                        .unwrap_or(Kind::Meal),
                    wire::WATER => current.filter(|k| k.drink()).unwrap_or(Kind::Water),
                    _ => Kind::Syringe,
                };
                // Local cancellation has priority over packets still in flight.
                if !local {
                    let mut u = Use::new(kind, 0);
                    u.accepted = true;
                    u.elapsed = kind.duration() * m.progress;
                    self.item = Some(u);
                    self.native_body = false;
                } else if let Some(item) = &mut self.item
                    && item.kind == kind
                {
                    item.elapsed = kind.duration() * m.progress;
                }
            }
            _ => {
                if let Some(old) = before {
                    match old.action {
                        wire::ROLL | wire::PRONE_TURN => self.roll = None,
                        wire::MANTLE | wire::VAULT | wire::CLIMB if self.action == old.action => {
                            self.ledge = None;
                            self.palm_side = None;
                            self.action = wire::IDLE;
                            self.progress = 0.;
                        }
                        wire::MEAL | wire::WATER | wire::SYRINGE if !local => self.item = None,
                        _ => {}
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sector0_medical::{BodyZone, MedItemKind, body_pose::TreatmentMotion};

    #[test]
    fn a_family_sample_keeps_the_exact_provision_in_both_views() {
        for (kind, action) in [
            (Kind::Meal, wire::MEAL),
            (Kind::Bar, wire::MEAL),
            (Kind::Can, wire::MEAL),
            (Kind::Water, wire::WATER),
            (Kind::Bottle, wire::WATER),
            (Kind::Drink, wire::WATER),
        ] {
            for local in [true, false] {
                let mut p = Pose {
                    item: Some(Use::new(kind, 2)),
                    ..Default::default()
                };
                let sample = Sample {
                    packet: wire::Motion {
                        action,
                        progress: 0.53,
                        ..Default::default()
                    },
                    from: 6,
                    travel: Vec3::ZERO,
                    blend: 1.,
                };
                p.playback(Some(sample), DVec3::ZERO, 0., local);
                let shown = p.item.unwrap();
                assert_eq!(shown.kind, kind);
                assert!((shown.elapsed - 0.53 * kind.duration()).abs() < 0.0001);
            }
        }
    }

    #[test]
    fn forced_pose_discards_the_entire_previous_action_including_its_clock() {
        let mut p = Pose {
            treatment: Some(super::super::medicine::Action {
                motion: TreatmentMotion {
                    zone: BodyZone::LeftArm,
                    item: MedItemKind::AsepticBandage,
                    progress: 0.4,
                    weight: 1.,
                    other: false,
                },
                duration: 2.,
                steps: 1,
            }),
            item: Some(Use::new(Kind::Water, 3)),
            ledge: Some(Vec3::NEG_Z),
            action: wire::CLIMB,
            progress: 0.4,
            ..Default::default()
        };
        p.playback(None, DVec3::ZERO, 0., false);
        assert!(p.item.is_none() && p.ledge.is_none() && p.treatment.is_some());
        assert_eq!((p.action, p.progress), (wire::IDLE, 0.));
    }

    #[test]
    fn a_late_provision_sample_cannot_restart_a_cancelled_local_action() {
        let mut p = Pose::default();
        let sample = Sample {
            packet: wire::Motion {
                action: wire::MEAL,
                progress: 0.4,
                ..Default::default()
            },
            from: 6,
            travel: Vec3::ZERO,
            blend: 1.,
        };
        p.playback(Some(sample), DVec3::ZERO, 0., true);
        assert!(p.item.is_none());
        assert!(
            p.stamp.is_none(),
            "must not advertise a rendered action that has ended"
        );
        p.playback(Some(sample), DVec3::ZERO, 0., false);
        assert!(p.item.is_some());
        assert_eq!(p.stamp.map(|s| s.action), Some(wire::MEAL));
    }

    #[test]
    fn stale_server_motion_packets_do_not_overwrite_local_roll_or_parkour() {
        let mut roll = Roll::from_input(Vec3::NEG_Z, 0.0, 1.0, false);
        roll.elapsed = 0.18;
        let idle_sample = Sample {
            packet: wire::Motion {
                action: wire::IDLE,
                progress: 0.0,
                ..Default::default()
            },
            from: 10,
            travel: Vec3::ZERO,
            blend: 1.,
        };
        let late_roll_sample = Sample {
            packet: wire::Motion {
                action: wire::ROLL,
                progress: 0.72,
                anchor: [0.0, 0.0, -1.0],
                ..Default::default()
            },
            from: 11,
            travel: Vec3::ZERO,
            blend: 1.,
        };

        // 1. Active local roll survives early RTT `IDLE` packet without getting cleared.
        let mut p = Pose {
            roll: Some(roll),
            ..Default::default()
        };
        p.playback(Some(idle_sample), DVec3::ZERO, 0., true);
        assert!(p.roll.is_some(), "local roll must survive stale IDLE packet");
        assert!((p.roll.unwrap().elapsed - 0.18).abs() < 1e-5);

        // 2. Active local parkour survives early RTT `IDLE` packet without overwriting progress/ledge.
        let mut pk = Pose {
            ledge: Some(Vec3::new(0.0, 1.0, -0.6)),
            action: wire::VAULT,
            progress: 0.35,
            ..Default::default()
        };
        pk.playback(Some(idle_sample), DVec3::ZERO, 0., true);
        assert!(pk.ledge.is_some());
        assert_eq!(pk.action, wire::VAULT);
        assert!((pk.progress - 0.35).abs() < 1e-5);

        // 3. Finished local roll is NOT replayed by a late server `ROLL` packet, while remote applies it.
        let mut finished = Pose::default();
        finished.playback(Some(late_roll_sample), DVec3::ZERO, 0., true);
        assert!(finished.roll.is_none());
        let mut remote = Pose::default();
        remote.playback(Some(late_roll_sample), DVec3::ZERO, 0., false);
        assert!(remote.roll.is_some());
    }
}
