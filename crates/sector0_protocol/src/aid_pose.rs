//! Opt-in visual samples, independent of the sector0:v1 action protocol.
//! A one-byte subscription is the only permitted serverbound message.
//! All numbers are big endian. Rotations use XYZW in the helper's frame.
pub const SUBSCRIBE: &[u8] = &[1];
pub const FRAME_BYTES: usize = 54;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AidPose {
    pub actor: u32,
    pub patient: u32,
    pub session: u32,
    pub elapsed: u16,
    pub surface: [f32; 3],
    pub rotation: [f32; 4],
    pub feet_delta: [f32; 3],
}
impl AidPose {
    fn valid(&self) -> bool {
        let norm = |v: &[f32]| v.iter().map(|x| x * x).sum::<f32>();
        self.actor != self.patient
            && norm(&self.feet_delta) <= 3. * 3.
            && norm(&self.surface) <= 6. * 6.
            && (norm(&self.rotation) - 1.).abs() <= 0.001
    }

    pub fn encode(self) -> Option<Vec<u8>> {
        if !self.valid() {
            return None;
        }
        let mut out = Vec::with_capacity(FRAME_BYTES);
        for id in [self.actor, self.patient, self.session] {
            out.extend_from_slice(&id.to_be_bytes());
        }
        out.extend_from_slice(&self.elapsed.to_be_bytes());
        for v in self
            .surface
            .into_iter()
            .chain(self.rotation)
            .chain(self.feet_delta)
        {
            out.extend_from_slice(&v.to_be_bytes());
        }
        Some(out)
    }

    pub fn decode(mut bytes: &[u8]) -> Option<Self> {
        fn take<const N: usize>(bytes: &mut &[u8]) -> Option<[u8; N]> {
            let (field, rest) = bytes.split_first_chunk::<N>()?;
            *bytes = rest;
            Some(*field)
        }
        fn vector<const N: usize>(bytes: &mut &[u8]) -> Option<[f32; N]> {
            let mut out = [0.; N];
            for v in &mut out {
                *v = f32::from_be_bytes(take(bytes)?);
            }
            Some(out)
        }
        if bytes.len() != FRAME_BYTES {
            return None;
        }
        let frame = Self {
            actor: u32::from_be_bytes(take(&mut bytes)?),
            patient: u32::from_be_bytes(take(&mut bytes)?),
            session: u32::from_be_bytes(take(&mut bytes)?),
            elapsed: u16::from_be_bytes(take(&mut bytes)?),
            surface: vector(&mut bytes)?,
            rotation: vector(&mut bytes)?,
            feet_delta: vector(&mut bytes)?,
        };
        frame.valid().then_some(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> AidPose {
        AidPose {
            actor: 3,
            patient: 5,
            session: 0xfedcba98,
            elapsed: 16,
            surface: [-0.5, 1.25, -1.],
            rotation: [0., 0., 0., 1.],
            feet_delta: [-0.25, 0., 1.],
        }
    }

    #[test]
    fn exact_java_frame_and_strict_length() {
        let bytes = sample().encode().unwrap();
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "0000000300000005fedcba980010bf0000003fa00000bf8000000000000000000000000000003f800000be800000000000003f800000"
        );
        assert_eq!(AidPose::decode(&bytes), Some(sample()));
        for n in 0..FRAME_BYTES {
            assert_eq!(AidPose::decode(&bytes[..n]), None);
        }
        let mut longer = bytes;
        longer.push(0);
        assert!(AidPose::decode(&longer).is_none());
    }
    #[test]
    fn rejects_bad_geometry_and_self_reference() {
        let good = sample();
        for bad in [
            AidPose {
                actor: good.patient,
                ..good
            },
            AidPose {
                rotation: [0.; 4],
                ..good
            },
            AidPose {
                rotation: [0., 0., 0., 1.5],
                ..good
            },
            AidPose {
                surface: [f32::NAN, 0., 0.],
                ..good
            },
            AidPose {
                feet_delta: [0., f32::INFINITY, 0.],
                ..good
            },
            AidPose {
                feet_delta: [2., 2., 2.],
                ..good
            },
            AidPose {
                surface: [9., 0., 0.],
                ..good
            },
        ] {
            assert!(bad.encode().is_none());
        }
        for i in 0..10 {
            let mut wire = good.encode().unwrap();
            let start = 14 + i * 4;
            wire[start..start + 4].copy_from_slice(&f32::NAN.to_be_bytes());
            assert!(AidPose::decode(&wire).is_none());
        }
    }
}
