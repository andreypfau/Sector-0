//! Shared presentation clocks and contact checks. No asset I/O on the game server.
use crate::messages::{
    BODY_ACTION_BIPOD_DEPLOY, BODY_ACTION_BIPOD_FOLD, BODY_ACTION_BIPOD_REST, BODY_ACTION_NONE,
};

// Arsenal 20 clip lengths from the motion export, in seconds.
// Columns: draw, stow, magazine check, inspection. Times are not
// divided by equip_speed_mult: that speed is already baked into the pose.
fn presentation(id: &str) -> Option<[f32; 4]> {
    Some(match id {
        "s0_pkm" => [1.020269, 0.910721, 3.020000, 3.651502],
        "s0_m249" => [0.923104, 0.829736, 2.780000, 3.444432],
        "s0_m240b" => [1.059235, 0.943045, 3.150000, 3.732216],
        "s0_rpk74" => [0.881933, 0.795245, 2.530000, 3.353967],
        "s0_sv98" => [0.923104, 0.829736, 2.590000, 3.444432],
        "s0_m24" => [0.875991, 0.790257, 2.650000, 3.340766],
        "awm_338" => [0.969300, 0.868310, 2.670000, 3.543959],
        "s0_m82" => [1.135551, 1.006118, 2.890000, 3.886797],
        "svds" => [0.893771, 0.805173, 2.530000, 3.380156],
        "ak12_2023" => [0.840000, 0.760000, 2.200000, 3.260000],
        "s0_ember" => [0.821779, 0.744647, 2.200000, 3.218561],
        "s0_cinder" => [0.747241, 0.681592, 2.030000, 3.044904],
        "m4a1_block2" => [0.803399, 0.729137, 2.130000, 3.176372],
        "s0_ochre" => [0.887860, 0.800216, 2.290000, 3.367097],
        "s0_dune" => [0.858069, 0.775201, 2.320000, 3.300724],
        "s0_slate" => [0.846040, 0.765084, 2.270000, 3.273652],
        "s0_rift" => [0.864059, 0.780236, 2.310000, 3.314146],
        "s0_taiga" => [0.861066, 0.777721, 2.270000, 3.307444],
        "s0_nocturne" => [0.833943, 0.754900, 2.200000, 3.246268],
        "s0_storm" => [0.899667, 0.810115, 2.510000, 3.393146],
        "glock17" => [0.615995, 0.569463, 1.970000, 2.720453],
        "deagle_50" => [0.740901, 0.676209, 2.170000, 3.029807],
        _ => return None,
    })
}

pub fn draw_s(id: &str) -> Option<f32> {
    presentation(id).map(|p| p[0])
}

pub fn stow_s(id: &str) -> Option<f32> {
    presentation(id).map(|p| p[1])
}

pub fn check_s(id: &str) -> Option<f32> {
    presentation(id).map(|p| p[2])
}

pub fn inspect_s(id: &str) -> Option<f32> {
    presentation(id).map(|p| p[3])
}

/// Shot-to-ready interval, including recoil, for manually operated actions.
pub fn cycle_s(id: &str) -> Option<f32> {
    Some(match id {
        "s0_rift" => 1.02,
        "s0_sv98" => 1.60,
        "s0_m24" => 1.46,
        "awm_338" => 1.78,
        _ => return None,
    })
}

// Deploy / fold seconds, forward contact distance and half-width in metres.
// Footprints come from the two lowest transformed vertices in the final deploy
// pose. The studio ledge centre sits 10.8 cm beyond the feet.
fn bipod_profile(id: &str) -> Option<(f32, f32, f64, f64)> {
    Some(match id {
        "s0_pkm" => (2.66, 2.32, 1.0201, 0.0938),
        "s0_m249" => (2.37, 2.07, 0.9395, 0.0972),
        "s0_m240b" => (2.66, 2.32, 1.1218, 0.1037),
        "s0_rpk74" => (2.16, 1.89, 1.2607, 0.0871),
        "s0_sv98" => (2.35, 2.05, 0.9911, 0.0813),
        "s0_m24" => (2.30, 2.01, 0.9972, 0.0890),
        "awm_338" => (2.44, 2.13, 0.9421, 0.0833),
        "s0_m82" => (2.66, 2.32, 0.9666, 0.1162),
        "svds" => (2.16, 1.89, 1.1113, 0.0911),
        _ => return None,
    })
}

pub fn bipod_timing(id: &str) -> Option<(f32, f32)> {
    bipod_profile(id).map(|(deploy, fold, _, _)| (deploy, fold))
}

/// Forward distance in metres from the actor origin to the line of contact.
pub fn bipod_reach(id: &str) -> Option<f32> {
    bipod_profile(id).map(|(_, _, reach, _)| reach as f32)
}

/// Probe the top of a one-block ledge beneath BOTH feet, and the space
/// above each. Minecraft yaw zero is +Z, right is -X.
pub fn bipod_supported(
    id: &str,
    [x, y, z]: [f64; 3],
    yaw_deg: f32,
    pitch_deg: f32,
    mut solid: impl FnMut([f64; 3]) -> bool,
) -> bool {
    let Some((_, _, reach, half_width)) = bipod_profile(id) else {
        return false;
    };
    if ![x, y, z].iter().all(|v| v.is_finite())
        || !yaw_deg.is_finite()
        || !pitch_deg.is_finite()
        || pitch_deg.abs() > 22.0
        || (y - y.round()).abs() > 0.035
    {
        return false;
    }
    let top = y.round() + 1.0;
    let (sin, cos) = f64::from(yaw_deg).to_radians().sin_cos();
    [0.352 - half_width, 0.352 + half_width]
        .into_iter()
        .all(|right| {
            let px = x - sin * reach - cos * right;
            let pz = z + cos * reach - sin * right;
            solid([px, top - 0.01, pz]) && !solid([px, top + 0.18, pz])
        })
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BipodState {
    pub action: u8,
    pub progress: f32,
    pub height_m: f32,
    anchor: [f64; 3],
    yaw: f32,
}

impl BipodState {
    pub fn deploy(anchor: [f64; 3], yaw: f32) -> Self {
        Self {
            action: BODY_ACTION_BIPOD_DEPLOY,
            height_m: 1.0,
            anchor,
            yaw,
            progress: 0.0,
        }
    }

    /// Once the legs are down the footprint belongs to the ledge, not to
    /// the moving sight line. The same probe is used on both peers.
    pub fn has_support(&self, id: &str, solid: impl FnMut([f64; 3]) -> bool) -> bool {
        bipod_supported(id, self.anchor, self.yaw, 0., solid)
    }

    pub fn foot_center(&self, id: &str) -> Option<[f64; 3]> {
        let (_, _, reach, _) = bipod_profile(id)?;
        let [x, y, z] = self.anchor;
        let (sin, cos) = f64::from(self.yaw).to_radians().sin_cos();
        Some([
            x - sin * reach - cos * 0.352,
            y.round() + 1.,
            z + cos * reach - sin * 0.352,
        ])
    }

    /// Keep a small margin inside the server's 24 degree validation cone.
    /// Only subtract the overshoot, preserving continuous yaw at +/-180.
    pub fn limit_look(&self, yaw: f32, pitch: f32) -> (f32, f32) {
        if !matches!(
            self.action,
            BODY_ACTION_BIPOD_DEPLOY | BODY_ACTION_BIPOD_REST
        ) {
            return (yaw, pitch);
        }
        let delta = (yaw - self.yaw + 180.).rem_euclid(360.) - 180.;
        (
            yaw - (delta - delta.clamp(-20., 20.)),
            pitch.clamp(-16., 16.),
        )
    }

    pub fn at_anchor(&self, pos: [f64; 3], yaw: f32) -> bool {
        self.anchor
            .iter()
            .zip(pos)
            .all(|(a, b)| (a - b).abs() <= 0.075)
            && (self.yaw - yaw).to_radians().cos() >= 24f32.to_radians().cos()
    }

    pub fn resting(&self) -> bool {
        self.action == BODY_ACTION_BIPOD_REST
    }

    pub fn busy(&self) -> bool {
        matches!(
            self.action,
            BODY_ACTION_BIPOD_DEPLOY | BODY_ACTION_BIPOD_FOLD
        )
    }

    /// Picking up early resumes at the matching hinge angle, not fully open.
    pub fn fold(&mut self) -> bool {
        if matches!(self.action, BODY_ACTION_NONE | BODY_ACTION_BIPOD_FOLD) {
            return false;
        }
        self.progress = 1.0 - self.progress;
        self.action = BODY_ACTION_BIPOD_FOLD;
        true
    }

    pub fn advance(&mut self, id: &str, dt: f32) {
        if !self.busy() {
            return;
        }
        let Some((deploy_s, fold_s)) = bipod_timing(id) else {
            *self = Self::default();
            return;
        };
        let deploying = self.action == BODY_ACTION_BIPOD_DEPLOY;
        let duration = if deploying { deploy_s } else { fold_s };
        self.progress += dt.max(0.0) / duration;
        if self.progress >= 1.0 - 1e-6 {
            if deploying {
                self.progress = 1.0;
                self.action = BODY_ACTION_BIPOD_REST;
            } else {
                *self = Self::default();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deployment_requires_both_feet_clearance_and_the_correct_weapon() {
        let ledge = |[x, y, z]: [f64; 3]| x.floor() == 0.0 && y.floor() == 64.0 && z.floor() == 1.0;
        let feet = [0.55, 64., 0.5];
        for id in [
            "s0_pkm", "s0_m249", "s0_m240b", "s0_rpk74", "s0_m82", "s0_m24", "s0_sv98", "svds",
            "awm_338",
        ] {
            assert!(bipod_supported(id, feet, 0., 0., ledge));
            assert!(!bipod_supported(id, [0.35, 64., 0.5], 0., 0., ledge));
            assert!(!bipod_supported(id, feet, 0., 0., |_| true));
            assert!(!bipod_supported(id, feet, 0., 0., |_| false));
            assert!(!bipod_supported(id, feet, 180., 0., ledge));
        }
        assert!(!bipod_supported("glock17", feet, 0., 0., ledge));
    }

    #[test]
    fn mounted_look_stops_at_sector_and_keeps_the_original_ledge() {
        let feet = [0.55, 64., 0.5];
        let ledge = |[x, y, z]: [f64; 3]| x.floor() == 0. && y.floor() == 64. && z.floor() == 1.;
        let mut b = BipodState::deploy(feet, 0.);
        b.advance("s0_pkm", 6.);
        assert!(b.resting());
        for (yaw, pitch) in [(150., 83.), (-179., -77.), (13., 11.)] {
            let (y, p) = b.limit_look(yaw, pitch);
            assert!(y.abs() <= 20. && p.abs() <= 16.);
            assert!(b.at_anchor(feet, y));
            assert!(b.has_support("s0_pkm", ledge));
        }
        assert!(!bipod_supported("s0_pkm", feet, 20., 0., ledge));
        assert!(!b.has_support("s0_pkm", |_| false));
        assert_eq!(b.limit_look(13., -7.), (13., -7.));
        b.fold();
        assert_eq!(b.limit_look(110., -38.), (110., -38.));
        let seam = BipodState::deploy(feet, 179.);
        assert_eq!(seam.limit_look(-179., 5.), (-179., 5.));
        assert_eq!(seam.limit_look(-120., 70.), (-161., 16.));
    }

    #[test]
    fn moving_reverses_partial_deployment_and_rest_waits_for_contact() {
        let p = [0.0, 64.0, 0.0];
        let mut b = BipodState::deploy(p, 179.);
        assert!(b.at_anchor(p, -179.));
        assert!(!b.at_anchor([0.11, 64.0, 0.0], 179.));
        assert!(!b.at_anchor(p, 130.));
        b.advance("s0_m24", 1.15);
        assert!(b.busy() && !b.resting());
        assert!(b.fold());
        assert!(!b.fold());
        assert!((b.progress - 0.5).abs() < 0.001);
        b.advance("s0_m24", 1.01);
        assert_eq!(b, BipodState::default());
        b = BipodState::deploy(p, 0.);
        for _ in 0..46 {
            b.advance("s0_m24", 0.05);
        }
        assert!(b.resting() && !b.busy());
        b.advance("s0_m24", 10.);
        assert!(b.resting());
        assert!(b.fold());
        assert!(!b.resting() && b.busy());
        b.advance("s0_m24", 2.01);
        assert_eq!(b, BipodState::default());
    }
}
