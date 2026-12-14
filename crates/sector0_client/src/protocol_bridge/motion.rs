//! Optional stride snapshots. Legacy servers use the local gait.
use super::*;
use sector0_protocol::motion::{self as wire, Motion, SUBSCRIBE};

pub(super) const CHANNEL: ResourceLocation<'static> = rl!("sector0:motion_v1");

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

impl Sector0ClientWorldState {
    pub(super) fn receive_motion(&mut self, packet: Motion, now: i64) {
        if self.motion_poses.len() >= 512 && !self.motion_poses.contains_key(&packet.actor) {
            self.motion_poses
                .retain(|_, track| now.saturating_sub(track.received) < SERVER_TICK_NS * 8);
            if self.motion_poses.len() >= 512 {
                return;
            }
        }
        self.motion_poses
            .entry(packet.actor)
            .or_default()
            .push(packet, now);
    }
    pub(crate) fn motion_pose(&self, id: u32, now: i64) -> Option<Sample> {
        self.motion_poses.get(&id)?.at(now)
    }
}
#[derive(Default, Debug, Clone, Copy)]
pub(crate) struct Track {
    previous: Option<Motion>,
    current: Option<Motion>,
    received: i64,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Sample {
    pub packet: Motion,
    pub from: u32,
    pub blend: f32,
}

impl Track {
    fn push(&mut self, packet: Motion, now: i64) {
        if let Some(old) = self.current {
            let stride = packet.tick.wrapping_sub(old.tick);
            if stride == 0 || stride > i32::MAX as u32 {
                return;
            }
        }
        let age = now.saturating_sub(self.received);
        self.previous = self.current.filter(|a| {
            a.action != wire::STOP
                && a.action == packet.action
                && a.tick.wrapping_add(1) == packet.tick
                && age <= SERVER_TICK_NS * 4
                && a.progress <= packet.progress
                && a.feet
                    .into_iter()
                    .zip(packet.feet)
                    .map(|(x, y)| (x - y).powi(2))
                    .sum::<f64>()
                    < 1.44
        });
        self.current = Some(packet);
        self.received = now;
    }
    fn at(&self, now: i64) -> Option<Sample> {
        let mut b = self.current?;
        let age = now.saturating_sub(self.received).max(0);
        if b.action == wire::STOP || age > SERVER_TICK_NS * 6 {
            return None;
        }
        let Some(a) = self.previous else {
            return Some(Sample {
                packet: b,
                from: b.tick,
                blend: 1.,
            });
        };
        let blend = (age as f32 / SERVER_TICK_NS as f32).min(1.);
        let mix = |a: f32, b: f32| a + (b - a) * blend;
        let turn = |a: f32, b: f32| a + (b - a).sin().atan2((b - a).cos()) * blend;
        b.phase = turn(a.phase, b.phase).rem_euclid(std::f32::consts::TAU);
        b.yaw = turn(a.yaw, b.yaw);
        b.pitch = mix(a.pitch, b.pitch);
        b.moving = mix(a.moving, b.moving);
        b.sprint = mix(a.sprint, b.sprint);
        b.prone = mix(a.prone, b.prone);
        b.crouch = mix(a.crouch, b.crouch);
        b.progress = mix(a.progress, b.progress);
        for (next, old) in b.feet.iter_mut().zip(a.feet) {
            *next = old + (*next - old) * f64::from(blend);
        }
        for (next, old) in b
            .steps
            .iter_mut()
            .flatten()
            .chain(&mut b.anchor)
            .zip(a.steps.into_iter().flatten().chain(a.anchor))
        {
            *next = mix(old, *next);
        }
        Some(Sample {
            packet: b,
            from: a.tick,
            blend,
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn step(tick: u32, phase: f32, x: f64, action: u8) -> Motion {
        Motion {
            actor: 2,
            tick,
            phase,
            feet: [x, 0., 0.],
            steps: [[0., 0., 0.02], [0., 0.1, 0.]],
            moving: 1.,
            action,
            ..Default::default()
        }
    }
    #[test]
    fn subframes_cross_phase_wrap_without_losing_a_planted_boot() {
        let mut t = Track::default();
        t.push(step(11, 6.2, 0., wire::IDLE), 0);
        let mut b = step(12, 0.25, 0.2, wire::IDLE);
        b.steps[0][2] = -0.18;
        t.push(b, SERVER_TICK_NS);
        let at = t.at(SERVER_TICK_NS * 3 / 2).expect("on time");
        assert_eq!(at.from, 11);
        assert!((at.blend - 0.5).abs() < 0.00001);
        assert!((at.packet.phase - 0.0834).abs() < 0.001);
        assert!((at.packet.steps[0][2] + 0.08).abs() < 0.00001);
        assert_eq!(at.packet.feet, [0.1, 0., 0.]);
    }

    #[test]
    fn ignores_repeats_and_reordered_snapshots_across_wrap_and_discard_on_stop() {
        let mut t = Track::default();
        t.push(step(u32::MAX, 0.1, 1., wire::ROLL), 0);
        t.push(step(0, 0.2, 1.1, wire::ROLL), SERVER_TICK_NS);
        t.push(step(u32::MAX, 5., 1., wire::IDLE), SERVER_TICK_NS * 2);
        t.push(step(0, 5., 1., wire::IDLE), SERVER_TICK_NS * 2);
        assert_eq!(
            t.at(SERVER_TICK_NS * 2).expect("turn").packet.action,
            wire::ROLL
        );
        t.push(step(1, 0.3, 1.2, wire::STOP), SERVER_TICK_NS * 3);
        t.push(step(0, 0.2, 1.1, wire::ROLL), SERVER_TICK_NS * 3);
        assert!(t.at(SERVER_TICK_NS * 3).is_none());
    }
    #[test]
    fn expires_missing_samples_and_never_blends_a_teleport_or_new_action() {
        let mut t = Track::default();
        t.push(step(10, 2., 5., wire::IDLE), 0);
        assert!(t.at(SERVER_TICK_NS * 8).is_none());
        t.push(step(11, 1., 160., wire::IDLE), SERVER_TICK_NS * 9);
        assert_eq!(t.at(SERVER_TICK_NS * 9).expect("tp").packet.feet[0], 160.);
        t.push(step(12, 0., 160., wire::MEAL), SERVER_TICK_NS * 10);
        assert_eq!(
            t.at(SERVER_TICK_NS * 10).expect("use").packet.action,
            wire::MEAL
        );
    }
}
