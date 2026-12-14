//! Opt-in presentation samples. The only serverbound data is SUBSCRIBE.
//! All positions are relative to the avatar, except the authoritative feet.
pub const SUBSCRIBE: &[u8] = &[1];
pub const IDLE: u8 = 0;
pub const ROLL: u8 = 1;
pub const PRONE_TURN: u8 = 2;
pub const MEAL: u8 = 3;
pub const WATER: u8 = 4;
pub const SYRINGE: u8 = 5;
pub const MANTLE: u8 = 17;
pub const VAULT: u8 = 18;
pub const CLIMB: u8 = 19;
pub const STOP: u8 = 255;

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Motion {
    pub actor: u32,
    pub tick: u32,
    pub feet: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub phase: f32,
    pub steps: [[f32; 3]; 2],
    pub moving: f32,
    pub sprint: f32,
    pub prone: f32,
    pub crouch: f32,
    pub action: u8,
    pub progress: f32,
    /// Relative lip in world axes. Roll samples carry their initial direction.
    pub anchor: [f32; 3],
    pub heading: f32,
}

const DIM: usize = 64;
const SCALE: f32 = 4096.;

impl Motion {
    fn valid(&self) -> bool {
        self.feet.into_iter().all(|v| v.abs() <= 32_000_000.)
            && [self.yaw, self.heading, self.phase]
                .into_iter()
                .all(|r| r.abs() <= std::f32::consts::TAU + 0.001)
            && self.pitch.abs() <= 1.58
            && self.steps.into_iter().flatten().all(|x| x.abs() <= 1.)
            && self.anchor.into_iter().all(|x| x.abs() <= 4.)
            && [
                self.sprint,
                self.moving,
                self.crouch,
                self.prone,
                self.progress,
            ]
            .into_iter()
            .all(|t| (0.0..=1.).contains(&t))
            && matches!(
                self.action,
                IDLE | ROLL | PRONE_TURN | MEAL | WATER | SYRINGE | CLIMB | MANTLE | VAULT | STOP
            )
    }
    /// 64 bytes. World positions retain their f64 precision. Local offsets
    /// and angles fit a signed 1/4096 grid, blend weights use 8 bits.
    pub fn encode(self) -> Option<Vec<u8>> {
        if !self.valid() {
            return None;
        }
        let mut out = Vec::with_capacity(DIM);
        out.extend_from_slice(&self.actor.to_be_bytes());
        out.extend_from_slice(&self.tick.to_be_bytes());
        for v in self.feet {
            out.extend_from_slice(&v.to_be_bytes());
        }
        for v in [self.yaw, self.pitch, self.phase, self.heading]
            .into_iter()
            .chain(self.steps.into_iter().flatten())
            .chain(self.anchor)
        {
            out.extend_from_slice(&((v * SCALE).round() as i16).to_be_bytes());
        }
        out.push(self.action);
        for weight in [
            self.moving,
            self.sprint,
            self.prone,
            self.crouch,
            self.progress,
        ] {
            out.push((weight * 255.).round() as u8);
        }
        Some(out)
    }
    pub fn decode(mut bytes: &[u8]) -> Option<Self> {
        fn take<const N: usize>(bytes: &mut &[u8]) -> Option<[u8; N]> {
            let (field, rest) = bytes.split_first_chunk::<N>()?;
            *bytes = rest;
            Some(*field)
        }
        if bytes.len() != DIM {
            return None;
        }
        let actor = u32::from_be_bytes(take(&mut bytes)?);
        let tick = u32::from_be_bytes(take(&mut bytes)?);
        let mut feet = [0.; 3];
        for v in &mut feet {
            *v = f64::from_be_bytes(take(&mut bytes)?);
        }
        let mut sample = || Some(f32::from(i16::from_be_bytes(take(&mut bytes)?)) / SCALE);
        let [yaw, pitch, phase, heading] = [sample()?, sample()?, sample()?, sample()?];
        let mut point = || Some([sample()?, sample()?, sample()?]);
        let steps = [point()?, point()?];
        let anchor = point()?;
        let [action] = take(&mut bytes)?;
        let [moving, sprint, prone, crouch, progress] =
            take::<5>(&mut bytes)?.map(|v| f32::from(v) / 255.);
        let p = Self {
            actor,
            tick,
            feet,
            yaw,
            pitch,
            phase,
            steps,
            moving,
            sprint,
            prone,
            crouch,
            action,
            progress,
            anchor,
            heading,
        };
        p.valid().then_some(p)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Motion {
        Motion {
            actor: 123,
            tick: u32::MAX,
            feet: [-29_999_998.125, -51.75, 32767.2],
            yaw: 6.25,
            pitch: -1.55,
            phase: 5.991,
            steps: [[0.092, 0.12, -0.27], [-0.002, 0.005, 0.31]],
            moving: 0.72,
            sprint: 0.45,
            prone: 0.51,
            crouch: 0.14,
            action: CLIMB,
            progress: 0.9,
            anchor: [0.6, 2., -0.58],
            heading: -2.75,
        }
    }
    #[test]
    fn accurate_hands_steps_and_pose_at_world_border() {
        let p = sample();
        let data = p.encode().expect("frame");
        assert!(data.len() <= 68);
        let q = Motion::decode(&data).expect("decoded");
        assert_eq!(
            (p.actor, p.tick, p.feet, p.action),
            (q.actor, q.tick, q.feet, q.action)
        );
        let one = |a: f32, b: f32| assert!((a - b).abs() <= 0.002, "{a} {b}");
        one(p.yaw, q.yaw);
        one(p.pitch, q.pitch);
        one(p.heading, q.heading);
        one(p.phase, q.phase);
        one(p.prone, q.prone);
        one(p.moving, q.moving);
        one(p.progress, q.progress);
        for (u, v) in p
            .steps
            .into_iter()
            .flatten()
            .chain(p.anchor)
            .zip(q.steps.into_iter().flatten().chain(q.anchor))
        {
            one(u, v);
        }
        assert_eq!(data, q.encode().expect("repeat"));
    }

    #[test]
    fn rejects_bad_values_missing_bytes_and_unknown_action() {
        let frame = sample();
        let mut data = frame.encode().expect("frame");
        for i in 0..data.len() {
            assert!(Motion::decode(&data[..i]).is_none());
        }
        data.push(0);
        assert!(Motion::decode(&data).is_none());
        for v in [
            Motion {
                action: 93,
                ..frame
            },
            Motion {
                phase: f32::NAN,
                ..frame
            },
            Motion {
                sprint: 1.5,
                ..frame
            },
            Motion {
                anchor: [f32::INFINITY; 3],
                ..frame
            },
            Motion {
                feet: [-36000000.; 3],
                ..frame
            },
        ] {
            assert!(v.encode().is_none());
        }
        data.pop();
        data[8..16].copy_from_slice(&f64::NAN.to_be_bytes());
        assert!(Motion::decode(&data).is_none());
    }
}
