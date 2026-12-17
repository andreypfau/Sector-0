//! Render-only choreography. Both views sample the existing parkour clock.
use super::{catalog::ClientWeaponCatalog, state::ParkourActionKind as Move};
use glam::Vec3;
use sector0_weapons::WeaponClass;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) enum Carry {
    Sidearm,
    Compact,
    #[default]
    Standard,
    Long,
    Wide,
    Heavy,
}

impl Carry {
    pub fn from_item(catalog: &ClientWeaponCatalog, id: &str) -> Self {
        catalog.weapon_def(id).map_or(Self::Standard, |w| {
            Self::classify(w.weapon_class, w.length_m, w.empty_mass_kg)
        })
    }

    fn classify(class: WeaponClass, length: f32, mass: f32) -> Self {
        match class {
            WeaponClass::Pistol => Self::Sidearm,
            WeaponClass::Shotgun => Self::Wide,
            WeaponClass::Sniper => Self::Long,
            // The current catalog has no separate support class. Heavy props
            // use their own animation without changing the protocol enum.
            WeaponClass::Rifle if mass >= 5. => Self::Heavy,
            WeaponClass::Rifle if length < 0.88 => Self::Compact,
            WeaponClass::Rifle => Self::Standard,
        }
    }

    pub fn sample(self, kind: Move, t: f32) -> Gesture {
        let t = if t.is_finite() { t.clamp(0., 1.) } else { 0. };
        // Timing is relative to the authoritative duration. A wider pose
        // settles early, and has a longer recovery after the feet clear.
        let (lead, tail, side, height, pitch, yaw, roll) = match self {
            Self::Sidearm => (0.25, 0.32, 0.055, 0.038, 17., -8., -12.),
            Self::Compact => (0.22, 0.28, 0.082, 0.069, 29., -12., -18.),
            Self::Standard => (0.20, 0.26, 0.107, 0.082, 38., -17., -21.),
            Self::Wide => (0.19, 0.25, 0.140, 0.056, 31., -26., -28.),
            Self::Long => (0.225, 0.27, 0.105, 0.069, 47., -9., -15.),
            Self::Heavy => (0.235, 0.31, 0.126, 0.026, 24., -31., -29.),
        };
        let arc = |up: f32, down: f32| smooth(t / up) * smooth((1. - t) / down);
        let load = smooth((t - 0.12) / 0.19) * smooth((0.69 - t) / 0.30);
        let grip = arc(lead, tail);
        let mut g = Gesture {
            kind: Some(kind),
            phase: t,
            load,
            weight: grip,
            ..Default::default()
        };
        match kind {
            Move::Climb2B => {
                g.weight = arc(0.215, 0.237);
                g.right = smooth((t - 0.018) / 0.18) * smooth((0.98 - t) / 0.216);
                g.left = smooth(t / 0.166) * smooth((0.995 - t) / 0.23);
                g.shift = Vec3::new(0.36, -0.69, 0.035) * g.weight;
                g.turn = Vec3::new(-48., -27., -30.) * g.weight;
            }
            Move::Mantle1B => {
                // The free hand bears weight until the leading foot takes over.
                g.left = smooth(t / 0.18) * smooth((0.79 - t) / 0.30);
                g.shift = Vec3::new(side, 0.67 * height, 0.065) * grip
                    + Vec3::new(0.013, -0.036, 0.013) * load;
                g.turn = Vec3::new(pitch * 0.72, yaw, roll) * grip + Vec3::new(-4., 0., 3.) * load;
            }
            Move::Vault1B => {
                g.left = smooth(t / 0.18) * smooth((0.79 - t) / 0.32);
                g.shift =
                    Vec3::new(side, height, 0.033) * grip + Vec3::new(0.022, -0.026, 0.) * load;
                g.turn = Vec3::new(pitch, yaw, roll) * grip + Vec3::new(3., -4., 5.) * load;
            }
        }
        g
    }
}

pub fn smooth(x: f32) -> f32 {
    let v = x.clamp(0., 1.);
    v * v * (3. - 2. * v)
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Gesture {
    pub kind: Option<Move>,
    pub phase: f32,
    pub shift: Vec3,
    pub turn: Vec3,
    pub weight: f32,
    pub load: f32,
    pub left: f32,
    pub right: f32,
}

impl Gesture {
    pub fn hidden(self) -> bool {
        self.kind == Some(Move::Climb2B) && self.weight >= 0.9999
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn traversal_profiles_follow_one_clock_and_hand_off_once() {
        let profiles = [
            Carry::Sidearm,
            Carry::Compact,
            Carry::Standard,
            Carry::Wide,
            Carry::Long,
            Carry::Heavy,
        ];
        assert_eq!(Carry::classify(WeaponClass::Rifle, 1.1, 6.3), Carry::Heavy);
        assert_eq!(Carry::classify(WeaponClass::Sniper, 1.2, 6.5), Carry::Long);
        for (i, profile) in profiles.iter().enumerate() {
            for other in profiles.iter().skip(i + 1) {
                assert!(
                    profile
                        .sample(Move::Vault1B, 0.4)
                        .turn
                        .distance(other.sample(Move::Vault1B, 0.4).turn)
                        > 5.
                );
            }
            for kind in [Move::Vault1B, Move::Mantle1B, Move::Climb2B] {
                for fps in [30., 60., 120.] {
                    let n = (fps * kind.duration_s()).ceil() as usize;
                    let mut prev = profile.sample(kind, 0.);
                    let mut handoffs = 0;
                    for k in 1..=n {
                        let next = profile.sample(kind, k as f32 / n as f32);
                        handoffs += usize::from(next.hidden() != prev.hidden());
                        assert!(next.shift.is_finite() && next.turn.is_finite());
                        assert!(next.shift.distance(prev.shift) * fps < 6.0);
                        assert!(next.turn.distance(prev.turn) * fps < 600.);
                        if kind != Move::Climb2B {
                            assert_eq!(next.right, 0.);
                        }
                        if kind != Move::Climb2B && (0.20..0.47).contains(&next.phase) {
                            assert_eq!(next.left, 1.);
                        }
                        prev = next;
                    }
                    assert_eq!(handoffs, if kind == Move::Climb2B { 2 } else { 0 });
                    assert_eq!(prev.weight + prev.left + prev.right, 0.);
                }
            }
        }
    }
}
