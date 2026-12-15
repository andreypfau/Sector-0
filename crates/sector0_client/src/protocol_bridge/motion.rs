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
    stride: Option<Stride>,
    travel: glam::Vec3,
    received: i64,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Sample {
    pub packet: Motion,
    pub from: u32,
    pub blend: f32,
    // Horizontal velocity direction for the pair of packets being drawn.
    pub travel: glam::Vec3,
}

impl Sample {
    /// Match a steady stride to its actual render root. In first and
    /// third person the camera predicts a position ahead of both network
    /// snapshots. Advancing by elapsed time here would slide on a wall.
    pub fn at_root(mut self, root: glam::DVec3, yaw: f32) -> Self {
        use sector0_medical::body_pose::{footwork::stride_at, gait::radians_per_block};
        let m = &mut self.packet;
        if !Stride::active(m) {
            return self;
        }
        let dir = glam::Quat::from_rotation_y(-yaw) * self.travel;
        let delta = (root - glam::DVec3::from_array(m.feet)).as_vec3();
        // Keep authored poses and pure-sideways tests intact, while allowing curved & diagonal runs (up to ~70 deg) without snapping.
        if dir.z.abs() < 0.35 || !delta.is_finite() || delta.length_squared() > 1.44 {
            return self;
        }
        let advance = delta.dot(self.travel) * radians_per_block(m.sprint);
        m.phase = (m.phase + advance).rem_euclid(std::f32::consts::TAU);
        m.steps = stride_at(m.phase, m.sprint, dir).map(|p| (p * m.moving).to_array());
        self
    }
}

// Use a short history for steady strides. Updates can arrive with
// identical foot positions, followed by two steps in the same tick.
#[derive(Clone, Copy, Debug)]
struct Stride {
    older: [Option<Motion>; 2],
    radians: f32,
    duration_ticks: f32,
}

impl Stride {
    fn active(m: &Motion) -> bool {
        m.action == wire::IDLE && m.moving > 0.88 && m.prone < 0.01 && m.crouch < 0.01
    }

    fn start(track: &Track, previous: Motion, packet: Motion, now: i64) -> Option<Self> {
        use sector0_medical::body_pose::gait::{RUN_PHASE, WALK_PHASE};
        // A firm sprint signal establishes a gait immediately. Otherwise
        // start with the ordinary single pair before buffering a walk.
        if !track.continuous(&previous, &packet) {
            return None;
        }
        let visible = track.at(now)?.packet;
        let radians = forward_phase(visible.phase, packet.phase);
        if !(0.0001..std::f32::consts::PI).contains(&radians) {
            return None;
        }
        // Most of the pace comes from the current gait. Correct the
        // remaining arc gradually so alternating empty and double ticks
        // do not visibly speed up and slow down the remote body.
        let dt = SERVER_TICK_NS as f32 * 1e-9;
        let cadence = WALK_PHASE + (RUN_PHASE - WALK_PHASE) * packet.sprint;
        let rate = 0.8 * cadence * dt + 0.2 * (radians * 0.5);
        Some(Self {
            older: [track.previous, track.stride.and_then(|r| r.older[0])],
            radians,
            duration_ticks: (radians / rate).clamp(2., 2.7),
        })
    }

    // Pick a real pair of received snapshots by distance through the
    // stride, so feet, elbows, root and their QA stamp all share one clock.
    fn interval(self, mut a: Motion, mut b: Motion, ticks: f32) -> (Motion, Motion, f32) {
        let mut left = self.radians * (1. - ticks / self.duration_ticks).max(0.);
        if left <= 0. {
            return (a, b, 1.);
        }
        for earlier in self.older {
            let span = forward_phase(a.phase, b.phase);
            let Some(earlier) = earlier else { break };
            if span >= left {
                break;
            }
            left -= span;
            b = a;
            a = earlier;
        }
        let span = forward_phase(a.phase, b.phase);
        let fraction = 1. - (left / span.max(f32::EPSILON)).min(1.);
        (a, b, fraction)
    }
}

fn heading(from: [f64; 3], to: [f64; 3]) -> Option<glam::Vec3> {
    (glam::DVec3::from_array(to) - glam::DVec3::from_array(from))
        .with_y(0.)
        .as_vec3()
        .try_normalize()
}

fn forward_phase(start: f32, end: f32) -> f32 {
    let arc = end - start;
    arc.sin().atan2(arc.cos()).max(0.)
}

impl Track {
    fn continuous(&self, a: &Motion, b: &Motion) -> bool {
        Stride::active(a) && Stride::active(b) && (self.previous.is_some() || a.sprint > 0.88)
    }
    fn push(&mut self, packet: Motion, now: i64) {
        if let Some(old) = self.current {
            let stride = packet.tick.wrapping_sub(old.tick);
            if stride == 0 || stride > i32::MAX as u32 {
                return;
            }
        }
        let age = now.saturating_sub(self.received);
        let previous = self.current.filter(|a| {
            a.action != wire::STOP
                && a.action == packet.action
                // An unchanged tick isn't published between two walking or running
                // poses. Keep the last real sample across that one gap.
                && match packet.tick.wrapping_sub(a.tick) {
                    1 => true,
                    2 => self.continuous(a,&packet),
                    _ => false,
                }
                && age <= SERVER_TICK_NS * 4
                && a.progress <= packet.progress
                && a.feet
                    .into_iter()
                    .zip(packet.feet)
                    .map(|(x, y)| (x - y).powi(2))
                    .sum::<f64>()
                    < 1.44
        });
        self.stride = previous.and_then(|a| Stride::start(self, a, packet, now));
        self.travel = previous.map_or(glam::Vec3::ZERO, |a| {
            heading(a.feet, packet.feet).unwrap_or(self.travel)
        });
        self.previous = previous;
        self.current = Some(packet);
        self.received = now;
    }
    fn at(&self, now: i64) -> Option<Sample> {
        let b = self.current?;
        let age = now.saturating_sub(self.received).max(0);
        if b.action == wire::STOP || age > SERVER_TICK_NS * 6 {
            return None;
        }
        let Some(a) = self.previous else {
            return Some(Sample {
                packet: b,
                from: b.tick,
                travel: glam::Vec3::ZERO,
                blend: 1.,
            });
        };
        let ticks = age as f32 / SERVER_TICK_NS as f32;
        let (a, mut b, blend) = self.stride.map_or_else(
            || (a, b, ticks.min(1.)),
            |stride| stride.interval(a, b, ticks),
        );
        let travel = heading(a.feet, b.feet).unwrap_or(self.travel);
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
        Some(
            Sample {
                packet: b,
                from: a.tick,
                travel,
                blend,
            }
            .at_root(glam::DVec3::from_array(b.feet), b.yaw),
        )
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
    // The local client can report one, one, zero and then two steps
    // over a four-tick window. Replay at three render rates, including
    // the 33/67 ms arrival intervals of a 30 Hz client.
    #[test]
    fn continuous_walk_and_sprint_cross_batched_positions_without_a_stuck_arm() {
        for hz in [30, 60, 144] {
            for omit_stationary in [false, true] {
                check_stride(hz, omit_stationary, false);
                check_stride(hz, omit_stationary, true);
            }
        }
    }

    fn check_stride(hz: i32, omit_stationary: bool, sprint: bool) {
        let angle = sector0_medical::body_pose::gait::radians_per_block(f32::from(sprint))
            * if sprint { 0.28 } else { 0.215 };
        let mut t = Track::default();
        let mut frames = Vec::new();
        let mut previous_phase = None;
        let mut next = 0;
        let mut x = 0.;
        let mut phase = 5_f32;
        let mut speeds = Vec::new();
        for frame in 0..hz * 4 {
            let now = i64::from(frame) * 1_000_000_000 / i64::from(hz);
            while i64::from(next) * SERVER_TICK_NS <= now {
                let travel: f32 = [1., 1., 0., 2.][next as usize % 4];
                x += (if sprint { 0.28 } else { 0.215 }) * f64::from(travel);
                phase = (phase + angle * travel).rem_euclid(std::f32::consts::TAU);
                let mut m = step(next, phase, x, wire::IDLE);
                m.sprint = f32::from(sprint);
                m.steps[0][2] = 0.24 * phase.cos();
                frames.push(m);
                if !omit_stationary || travel > 0. {
                    t.push(m, now);
                }
                next += 1;
            }
            let s = t.at(now).unwrap();
            // Every presented pose must be bracketed by two original
            // server snapshots. Never manufacture a future footstep.
            let a = frames[s.from as usize];
            let b = frames[s.packet.tick as usize];
            let mix = |x: f32, y: f32| x + (y - x) * s.blend;
            assert!((mix(a.steps[0][2], b.steps[0][2]) - s.packet.steps[0][2]).abs() < 1e-5);
            let root = a.feet[0] + (b.feet[0] - a.feet[0]) * f64::from(s.blend);
            assert!((root - s.packet.feet[0]).abs() < 1e-5);
            assert!(x - root < 0.84 && root <= x + 1e-5);
            if let Some(last) = previous_phase
                && frame > hz
            {
                let delta: f32 = s.packet.phase - last;
                speeds.push(delta.sin().atan2(delta.cos()) * hz as f32);
            }
            previous_phase = Some(s.packet.phase);
        }
        let mean = speeds.iter().sum::<f32>() / speeds.len() as f32;
        let variance = speeds.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / speeds.len() as f32;
        assert!((mean - 20. * angle).abs() < 0.15, "{hz} Hz, mean {mean}");
        let stalled = speeds.iter().filter(|v| **v < 0.1).count();
        assert_eq!(stalled, 0, "{hz} Hz, phase frozen");
        assert!(
            variance.sqrt() < 2.8,
            "{hz} Hz, deviation {}",
            variance.sqrt()
        );
    }

    #[test]
    fn only_a_single_omitted_update_during_a_run_can_be_bridged() {
        for (tick, sprint, expected) in [(0, 1., u32::MAX - 1), (0, 0., 0), (1, 1., 1)] {
            let mut t = Track::default();
            let mut a = step(u32::MAX - 1, 6., 0., wire::IDLE);
            let mut b = step(tick, 0.6, 0.4, wire::IDLE);
            a.sprint = sprint;
            b.sprint = sprint;
            t.push(a, 0);
            t.push(b, 2 * SERVER_TICK_NS);
            let s = t.at(2 * SERVER_TICK_NS).unwrap();
            assert_eq!(s.from, expected);
            assert_eq!(s.packet.tick, tick);
        }
    }

    #[test]
    fn subframes_keep_grounded_walk_and_free_arms_during_a_change_of_pace() {
        use glam::{DVec3, Vec3};
        use sector0_medical::body_pose::{BaseMotion, footwork::Footwork};
        for hz in [30, 60, 144] {
            let mut steps = Footwork::default();
            let mut track = Track::default();
            let mut pose = BaseMotion::default();
            let mut tick = 0_u32;
            let mut z = 0.;
            let mut air = 0;
            let mut samples = 0;
            let mut previous: Option<[Vec3; 2]> = None;
            for frame in 0..hz * 7 {
                let now = i64::from(frame) * 1_000_000_000 / i64::from(hz);
                while i64::from(tick) * SERVER_TICK_NS <= now {
                    let sprint = (62..108).contains(&tick);
                    let walking = (6..130).contains(&tick);
                    let speed = if !walking {
                        0.
                    } else if sprint {
                        5.61
                    } else {
                        4.3
                    };
                    let scale = [1., 1., 0., 2.][tick as usize % 4];
                    let distance = f64::from(speed * scale) * 0.05;
                    z -= distance;
                    pose.sprint += (f32::from(sprint) - pose.sprint) * 0.45;
                    pose.moving += (f32::from(walking) - pose.moving) * 0.50;
                    steps.step(&mut pose, DVec3::Z * z, 0., speed * scale, 0.05, None);
                    if distance > 0. || tick.is_multiple_of(4) || !walking {
                        let mut m = step(tick, pose.phase, 0., wire::IDLE);
                        m.feet[2] = z;
                        m.steps = pose.steps.map(|v| v.to_array());
                        m.sprint = pose.sprint;
                        m.moving = pose.moving;
                        track.push(m, now);
                    }
                    tick += 1;
                }
                let s = track.at(now).unwrap().packet;
                let b = BaseMotion {
                    steps: s.steps.map(Vec3::from_array),
                    phase: s.phase,
                    sprint: s.sprint,
                    moving: s.moving,
                    ..Default::default()
                }
                .solve(None);
                let arm = [b[7].w_axis.truncate(), b[10].w_axis.truncate()];
                if let Some(old) = previous {
                    for i in [0, 1] {
                        assert!(
                            arm[i].distance(old[i]) < 0.24,
                            "{hz} Hz, frame {frame}, {}",
                            arm[i].distance(old[i])
                        );
                    }
                }
                previous = Some(arm);
                if (20..60).contains(&tick) {
                    let bottom = |i: usize| {
                        b[i].w_axis.y - 0.125 * (b[i].z_axis.y.abs() + b[i].x_axis.y.abs())
                    };
                    let floor = bottom(13).min(bottom(16));
                    assert!(floor >= -0.002);
                    air += i32::from(floor > 0.020);
                    samples += 1;
                }
            }
            assert_eq!(air, 0, "{hz} Hz, {air} out of {samples} unsupported frames");
        }
    }

    #[test]
    fn planted_pose_uses_the_rendered_root_during_prediction_and_packet_gaps() {
        use glam::{DVec3, Vec3};
        use sector0_medical::body_pose::gait::radians_per_block;
        for sprint in [0_f32, 1.] {
            for hz in [30, 60, 144] {
                let mut stream = Track::default();
                let mut tick = 0;
                let mut z = 0.;
                let speed = if sprint > 0. { 5.61 } else { 4.3 };
                let rate = radians_per_block(sprint);
                let mut checks = 0;
                for frame in 0..hz * 4 {
                    let now = i64::from(frame) * 1_000_000_000 / i64::from(hz);
                    while i64::from(tick) * SERVER_TICK_NS <= now {
                        z += [1., 0., 2., 1.][tick as usize % 4] * speed / 20.;
                        let angle = (z as f32 * rate).rem_euclid(std::f32::consts::TAU);
                        let mut m = step(tick, angle, 0., wire::IDLE);
                        m.sprint = sprint;
                        m.feet[2] = -z;
                        stream.push(m, now);
                        tick += 1;
                    }
                    if frame < hz {
                        continue;
                    }
                    let at = speed * (f64::from(frame) / f64::from(hz) + 0.05);
                    let root = -DVec3::Z * at;
                    let stamp = stream.at(now).unwrap();
                    let s = stamp.at_root(root, 0.).packet;
                    let error = s.phase - at as f32 * rate;
                    assert!(
                        error.sin().atan2(error.cos()).abs() < 0.0001,
                        "{frame} @ {hz}Hz {sprint} {error}"
                    );
                    for (i, foot) in s.steps.map(Vec3::from_array).into_iter().enumerate() {
                        let flat = ((at as f32 * rate / std::f32::consts::PI - i as f32) * 0.5)
                            .round()
                            * 2.
                            + i as f32;
                        let mark = flat * std::f32::consts::PI / rate;
                        if (at as f32 - mark).abs() < 0.21 {
                            assert!(
                                (at as f32 - foot.z - mark).abs() < 0.001 && foot.y.abs() < 1e-4
                            );
                            checks += 1;
                        }
                    }
                }
                assert!(checks > hz / 2);
            }
        }
    }

    #[test]
    fn stride_never_delays_a_new_action_a_teleport_or_a_stop() {
        for action in [wire::MEAL, wire::ROLL, wire::STOP, wire::IDLE] {
            let mut t = Track::default();
            for tick in 1..8 {
                let mut m = step(tick, 0.52 * tick as f32, 0.28 * f64::from(tick), wire::IDLE);
                m.sprint = 1.;
                t.push(m, i64::from(tick) * SERVER_TICK_NS);
            }
            let now = 8 * SERVER_TICK_NS;
            let x = if action == wire::IDLE { 43. } else { 2. };
            t.push(step(8, 0.2, x, action), now);
            if action == wire::STOP {
                assert!(t.at(now).is_none());
            } else {
                let s = t.at(now).unwrap();
                assert_eq!((s.from, s.packet.tick, s.packet.action), (8, 8, action));
                assert_eq!(s.packet.feet[0], x);
            }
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
