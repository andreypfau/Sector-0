//! Camera-relative visual lag of a held object. Only the displayed pose changes.
#[derive(Default)]
pub struct LookLag {
    previous: Option<[f32; 2]>,
    offset: [f32; 2],
    velocity: [f32; 2],
    bank_deg: f32,
    bank_velocity: f32,
}

impl LookLag {
    pub(super) fn bank(&self) -> f32 {
        self.bank_deg
    }

    /// Offsets the stored previous camera angles by camera recoil so recoil kicks never fool
    /// `LookLag` into dragging the weapon in the opposite direction.
    pub(super) fn compensate_recoil(&mut self, delta_deg: [f32; 2]) {
        if let Some(prev) = self.previous.as_mut()
            && delta_deg[0].is_finite()
            && delta_deg[1].is_finite()
        {
            prev[0] = (prev[0] + delta_deg[0] + 180.).rem_euclid(360.) - 180.;
            prev[1] = (prev[1] + delta_deg[1]).clamp(-89.9, 89.9);
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn update(&mut self, current: Option<[f32; 2]>, dt: f32) -> [f32; 2] {
        self.update_with_inertia(current, dt, 1.0)
    }

    /// Updates camera-turn inertia lag scaled by `HandlingFeelProfile.turn_inertia_mult`
    /// (`1.0` preserves identical behavior for all existing rifles).
    pub(super) fn update_with_inertia(
        &mut self,
        current: Option<[f32; 2]>,
        dt: f32,
        inertia_mult: f32,
    ) -> [f32; 2] {
        self.update_with_zoom(current, dt, inertia_mult, 1.0)
    }

    /// Updates camera-turn inertia lag while compensating for ADS zoom sensitivity scaling so the
    /// weapon barrel still trails naturally behind physical mouse movement instead of gluing to the viewport.
    pub(super) fn update_with_zoom(
        &mut self,
        current: Option<[f32; 2]>,
        dt: f32,
        inertia_mult: f32,
        speed_mult: f32,
    ) -> [f32; 2] {
        let m = if inertia_mult.is_finite() {
            inertia_mult.clamp(0.4, 2.5)
        } else {
            1.0
        };
        let sm = if speed_mult.is_finite() {
            speed_mult.clamp(1.0, 5.0)
        } else {
            1.0
        };
        self.follow_scaled(current, dt, [5.85 * m, 4.55 * m], m, sm)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    fn follow(&mut self, current: Option<[f32; 2]>, dt: f32, limits: [f32; 2]) -> [f32; 2] {
        self.follow_scaled(current, dt, limits, 1.0, 1.0)
    }

    fn follow_scaled(
        &mut self,
        current: Option<[f32; 2]>,
        dt: f32,
        limits: [f32; 2],
        inertia_mult: f32,
        speed_mult: f32,
    ) -> [f32; 2] {
        let Some(angles) = current.filter(|a| a.iter().all(|v| v.is_finite())) else {
            *self = Self::default();
            return [0.; 2];
        };
        let Some(last) = self.previous.replace(angles) else {
            return [0.; 2];
        };
        let delta = [
            (angles[0] - last[0] + 180.).rem_euclid(360.) - 180.,
            angles[1] - last[1],
        ];
        if !dt.is_finite() || !(0.00001..=0.1).contains(&dt) || delta.iter().any(|d| d.abs() > 65.)
        {
            self.offset = [0.; 2];
            self.velocity = [0.; 2];
            self.bank_deg = 0.;
            self.bank_velocity = 0.;
            return self.offset;
        }
        // Default input is 0.15 degrees per unit. The old linear response was
        // 0.045 / 0.15 / 10 = 0.03 seconds. Both axes now start at half that slope.
        let speed = delta.map(|d| (d / dt) * speed_mult);
        let omega = 28. / inertia_mult.sqrt();
        let bank_omega = 18. / inertia_mult.sqrt();
        for (i, limit) in limits.into_iter().enumerate() {
            let target = -limit * (speed[i] * 0.015 * inertia_mult / limit).tanh();
            damp(&mut self.offset[i], &mut self.velocity[i], target, omega, dt);
        }
        // Keep a small, slower bank independent from the lateral travel.
        damp(
            &mut self.bank_deg,
            &mut self.bank_velocity,
            0.85 * inertia_mult * (speed[0] / 480.).tanh(),
            bank_omega,
            dt,
        );
        self.offset
    }
}

/// Exact critically damped step for a constant target across one frame.
fn damp(position: &mut f32, velocity: &mut f32, target: f32, omega: f32, dt: f32) {
    let decay = (-omega * dt).exp();
    let x = *position - target;
    let v = *velocity + omega * x;
    *position = target + (x + v * dt) * decay;
    *velocity = (*velocity - omega * v * dt) * decay;
}

#[cfg(test)]
mod replay;

#[cfg(test)]
mod tests {
    use super::*;
    fn sweep(rate: u32, speed: f32) -> (f32, f32, f32) {
        let mut state = LookLag::default();
        let dt = 1. / rate as f32;
        let mut peak = 0.0_f32;
        let mut reverse = 0.0_f32;
        let mut end = 0.;
        let mut yaw = 179.0_f32;
        state.update(Some([yaw, 0.]), dt);
        for n in 0..(2 * rate) {
            let v = if n < rate / 2 {
                speed
            } else if n < rate {
                -speed
            } else {
                0.
            };
            yaw = (yaw + v * dt + 180.).rem_euclid(360.) - 180.;
            let [x, y] = state.update(Some([yaw, 0.]), dt);
            assert!(x.is_finite() && y == 0.);
            peak = peak.min(x);
            reverse = reverse.max(x);
            if n > rate {
                assert!(x >= -0.001 && x <= end + 0.001);
            }
            end = x;
        }
        (peak, reverse, end)
    }
    #[test]
    fn fast_and_slow_turns_match_at_common_frame_rates() {
        for speed in [16., 120., 620.] {
            let (reference, _, _) = sweep(60, speed);
            for rate in [30, 60, 144] {
                let (negative, positive, end) = sweep(rate, speed);
                assert!(((negative - reference) / reference).abs() < 0.05);
                assert!((negative + positive).abs() < 0.01 && end.abs() < 0.001);
                if speed == 16. {
                    assert!(positive > 0.1 && positive < 0.37)
                }
                if speed == 620. {
                    assert!(positive > 4.5 && positive < 5.86)
                }
            }
        }
    }
    #[test]
    fn roll_is_independently_damped_and_cuts_forget_all_axes() {
        let mut lag = LookLag::default();
        for n in 0..=24 {
            lag.update(Some([n as f32 * 12., 0.]), 1. / 60.);
        }
        let bank = lag.bank();
        assert!((0.55..=0.9).contains(&bank));
        let [yaw, _] = lag.update(Some([288., 0.]), 0.1);
        assert!(lag.bank() / bank > yaw.abs() / 5.85);
        assert_eq!(lag.update(None, 0.01), [0., 0.]);
        assert_eq!(lag.bank(), 0.);
        assert_eq!(lag.update(Some([307., 12.]), 0.01), [0., 0.]);
    }

    #[test]
    fn resets_on_lost_focus_and_camera_cuts() {
        let mut s = LookLag::default();
        for v in [
            Some([25., 10.]),
            None,
            Some([160., 0.]),
            Some([0., -80.]),
            Some([f32::NAN, 0.]),
        ] {
            assert_eq!(s.update(v, 1. / 60.), [0.; 2]);
        }
    }
}
