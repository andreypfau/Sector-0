//! Presentation-only timeline, following ClientWorldState.UavClientEntity in Java.
use super::{ClientUavRecord, JITTER_BUFFER_NS, SERVER_TICK_NS, SNAPSHOT_RING_CAP, lerp_angle};
use glam::{DVec3, EulerRot, Quat};
use sector0_protocol::messages::UavFlightPhase;
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug)]
pub(crate) struct UavPose {
    pub pos: DVec3,
    pub body: Quat,
    pub gimbal_yaw: f32,
    pub gimbal_pitch: f32,
    velocity: DVec3,
}

impl From<&ClientUavRecord> for UavPose {
    fn from(u: &ClientUavRecord) -> Self {
        Self {
            pos: DVec3::from_array(u.pos),
            body: Quat::from_euler(EulerRot::YXZ, u.yaw_rad, u.pitch_rad, u.roll_rad),
            gimbal_yaw: u.gimbal_yaw_rad,
            gimbal_pitch: u.gimbal_pitch_rad,
            velocity: if u.flight_phase == UavFlightPhase::GroundedIdle {
                DVec3::ZERO
            } else {
                DVec3::from_array(u.vel.map(f64::from))
            },
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct UavTrack {
    frames: VecDeque<(i64, UavPose)>,
    last_tick: u32,
    clock_offset: Option<i64>,
    pub(super) sampled: Option<UavPose>,
}

impl UavTrack {
    pub(super) fn push(&mut self, pose: UavPose, tick: u32, now: i64) {
        let mut time = now;
        if tick != 0 {
            let server = i64::from(tick) * SERVER_TICK_NS;
            let offset = self.clock_offset.get_or_insert(now - server);
            let error = now - server - *offset;
            if error.abs() > 1_500_000_000 {
                *offset = now - server;
                self.frames.clear();
                self.sampled = None;
            } else {
                let gain = if error.abs() > 40_000_000 { 0.14 } else { 0.06 };
                *offset += (error as f64 * gain).round() as i64;
            }
            time = server + *offset;
        }
        if let Some((last, prev)) = self.frames.back_mut() {
            if tick != 0 && tick == self.last_tick {
                *prev = pose;
                *last = time.max(*last);
                return;
            }
            let step = if self.last_tick > 0 && tick > self.last_tick {
                i64::from((tick - self.last_tick).min(2)) * SERVER_TICK_NS / 2
            } else {
                1_000_000
            };
            time = time.max(*last + step);
        }
        self.last_tick = tick;
        if self.frames.len() >= SNAPSHOT_RING_CAP {
            self.frames.pop_front();
        }
        self.frames.push_back((time, pose));
    }

    pub(crate) fn sample_at(&mut self, now: i64) {
        self.sampled = self.sample(now.saturating_sub(JITTER_BUFFER_NS));
    }

    fn sample(&self, time: i64) -> Option<UavPose> {
        let mut frames = self.frames.iter().copied();
        let (mut t0, mut a) = frames.next()?;
        if time <= t0 || self.frames.len() == 1 {
            return Some(a);
        }
        for (t1, b) in frames {
            if time <= t1 {
                let t = (time - t0) as f64 / (t1 - t0) as f64;
                return Some(UavPose {
                    pos: a.pos.lerp(b.pos, t),
                    body: a.body.slerp(b.body, t as f32).normalize(),
                    gimbal_yaw: lerp_angle(a.gimbal_yaw, b.gimbal_yaw, t as f32),
                    gimbal_pitch: lerp_angle(a.gimbal_pitch, b.gimbal_pitch, t as f32),
                    velocity: a.velocity.lerp(b.velocity, t),
                });
            }
            (t0, a) = (t1, b);
        }
        // Brief, damped continuation only. Never drift indefinitely on a stale packet.
        let dt = ((time - t0) as f64 * 1e-9).min(0.16);
        a.pos += a.velocity * (dt * (1.0 - 0.35 * dt / 0.16));
        Some(a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn yaw_wrap_duplicate_ticks_and_long_gaps_are_bounded() {
        let mut track = UavTrack::default();
        let pose = |angle: f32| UavPose {
            pos: DVec3::ZERO,
            velocity: DVec3::X,
            body: Quat::from_rotation_y(angle.to_radians()),
            gimbal_yaw: angle.to_radians(),
            gimbal_pitch: 0.0,
        };
        track.push(pose(179.0), 1, 0);
        track.push(pose(-170.0), 2, SERVER_TICK_NS);
        track.push(pose(-179.0), 2, SERVER_TICK_NS);
        let mid = track.sample(SERVER_TICK_NS / 2).unwrap();
        assert!(mid.gimbal_yaw.cos() < -0.99999);
        assert!((mid.body * glam::Vec3::Z).z < -0.99999);
        assert!((track.sample(2_000_000_000).unwrap().pos.x - 0.104).abs() < 1e-6);
        track.push(pose(0.0), 3, 5_000_000_000);
        assert_eq!(track.frames.len(), 1);
        assert_eq!(track.sample(6_000_000_000).unwrap().pos, DVec3::ZERO);
    }
}
