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

    /// Subtle viewmodel lateral/vertical translational turn-drag `[dx_m, dy_m]` (`±0.015 m` X, `±0.010 m` Y).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn linear_offset(&self) -> [f32; 2] {
        [
            (self.offset[0] * 0.0024).clamp(-0.015, 0.015),
            (-self.offset[1] * 0.0021).clamp(-0.010, 0.010),
        ]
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
        let zeta = lag_zeta(inertia_mult);
        for (i, limit) in limits.into_iter().enumerate() {
            let target = -limit * (speed[i] * 0.015 * inertia_mult / limit).tanh();
            damp_underdamped(
                &mut self.offset[i],
                &mut self.velocity[i],
                target,
                omega,
                zeta,
                dt,
            );
        }
        // Keep a tactile, slower bank independent from the lateral travel (~2.4 deg roll into turns).
        damp_underdamped(
            &mut self.bank_deg,
            &mut self.bank_velocity,
            2.4 * inertia_mult * (speed[0] / 480.).tanh(),
            bank_omega,
            zeta,
            dt,
        );
        self.offset
    }
}

/// Slightly underdamped ratio (`0.74..=0.82`) so heavier rifles swing with tactile weight & settle overshoot.
fn lag_zeta(inertia_mult: f32) -> f32 {
    (0.82 - (inertia_mult - 0.8).max(0.0) * 0.08).clamp(0.74, 0.82)
}

/// Exact slightly-underdamped step for a constant target across one frame (framerate-invariant).
fn damp_underdamped(
    position: &mut f32,
    velocity: &mut f32,
    target: f32,
    omega: f32,
    zeta: f32,
    dt: f32,
) {
    if zeta >= 0.9999 {
        damp(position, velocity, target, omega, dt);
        return;
    }
    let gamma = zeta * omega;
    let omega_d = omega * (1.0 - zeta * zeta).max(1e-6).sqrt();
    let decay = (-gamma * dt).exp();
    let (sin_t, cos_t) = (omega_d * dt).sin_cos();
    let x = *position - target;
    let b = (*velocity + gamma * x) / omega_d;
    let next_p = target + decay * (x * cos_t + b * sin_t);
    let next_v = decay * ((b * omega_d - x * gamma) * cos_t - (x * omega_d + b * gamma) * sin_t);
    if next_p.is_finite() && next_v.is_finite() {
        *position = next_p;
        *velocity = next_v;
    } else {
        *position = 0.;
        *velocity = 0.;
    }
}

/// Exact critically damped step for a constant target across one frame.
#[cfg_attr(not(test), allow(dead_code))]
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
    fn sweep(rate: u32, speed: f32) -> (f32, f32, f32, f32) {
        let mut state = LookLag::default();
        let dt = 1. / rate as f32;
        let mut peak = 0.0_f32;
        let mut reverse = 0.0_f32;
        let mut end = 0.;
        let mut max_overshoot = 0.0_f32;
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
            if n >= rate {
                max_overshoot = max_overshoot.max((-x).max(0.0));
            }
            end = x;
        }
        (peak, reverse, end, max_overshoot)
    }
    #[test]
    fn fast_and_slow_turns_match_at_common_frame_rates() {
        for speed in [16., 120., 620.] {
            let (reference, _, _, _) = sweep(60, speed);
            for rate in [30, 60, 144] {
                let (negative, positive, end, max_overshoot) = sweep(rate, speed);
                assert!(((negative - reference) / reference).abs() < 0.05);
                assert!(
                    (negative + positive).abs() <= positive * 0.04,
                    "asymmetry too wide at speed={speed} rate={rate}: neg={negative} pos={positive}"
                );
                assert!(
                    max_overshoot <= positive * 0.08,
                    "underdamped settle overshoot exceeded 8% of peak: {max_overshoot} vs {positive}"
                );
                assert!(end.abs() < 0.001, "failed to converge cleanly: end={end}");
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
        assert!(
            (1.8..=2.5).contains(&bank),
            "expected ~2.2-2.4 deg roll bank on fast turn, got {bank}"
        );
        let [yaw, _] = lag.update(Some([288., 0.]), 0.1);
        assert!(lag.bank() / bank > yaw.abs() / 5.85);
        assert_eq!(lag.update(None, 0.01), [0., 0.]);
        assert_eq!(lag.bank(), 0.);
        assert_eq!(lag.linear_offset(), [0., 0.]);
        assert_eq!(lag.update(Some([307., 12.]), 0.01), [0., 0.]);
    }

    #[test]
    fn underdamped_zeta_scales_with_inertia_and_settles_with_bounded_overshoot() {
        for m in [0.4_f32, 0.8, 1.0, 1.3, 1.8, 2.5] {
            let z = lag_zeta(m);
            assert!(
                (0.74..=0.82).contains(&z),
                "zeta must stay within [0.74, 0.82] for inertia={m}, got {z}"
            );
        }
        assert!(lag_zeta(1.6) < lag_zeta(0.8));

        let mut heavy = LookLag::default();
        let dt = 1. / 60.;
        heavy.update_with_inertia(Some([0., 0.]), dt, 1.6);
        let mut yaw = 0.0_f32;
        let mut peak = 0.0_f32;
        for _ in 0..30 {
            yaw = (yaw + 480. * dt + 180.).rem_euclid(360.) - 180.;
            let [x, _] = heavy.update_with_inertia(Some([yaw, 0.]), dt, 1.6);
            peak = peak.max(x.abs());
        }
        let mut overshoot = 0.0_f32;
        let mut end = 0.0_f32;
        for _ in 0..90 {
            let [x, _] = heavy.update_with_inertia(Some([yaw, 0.]), dt, 1.6);
            overshoot = overshoot.max(x.max(0.0));
            end = x;
        }
        assert!(
            overshoot > peak * 0.005 && overshoot <= peak * 0.08,
            "heavy rifle should exhibit bounded tactile overshoot: peak={peak:.3}, overshoot={overshoot:.4}"
        );
        assert!(end.abs() < 0.001, "heavy rifle must settle cleanly: {end}");
    }

    #[test]
    fn linear_offset_tracks_turns_within_clamps_and_settles_to_zero() {
        let mut lag = LookLag::default();
        let dt = 1. / 60.;
        lag.update(Some([0., 0.]), dt);
        let mut yaw = 0.0_f32;
        let mut pitch = 0.0_f32;
        for _ in 0..20 {
            yaw += 600. * dt;
            pitch = (pitch + 240. * dt).clamp(-89., 89.);
            lag.update(Some([yaw, pitch]), dt);
        }
        let [dx, dy] = lag.linear_offset();
        assert!(
            dx < -0.005 && dx >= -0.015,
            "right turn must drag viewmodel left within -0.015 m: dx={dx}"
        );
        assert!(
            dy > 0.003 && dy <= 0.010,
            "downward pitch must drag viewmodel up within +0.010 m: dy={dy}"
        );

        // Extreme heavy turn stays strictly clamped to ±0.015 m X / ±0.010 m Y.
        let mut extreme = LookLag::default();
        extreme.update_with_inertia(Some([0., 0.]), dt, 2.2);
        let mut ey = 0.0_f32;
        let mut ep = 0.0_f32;
        for _ in 0..15 {
            ey = (ey + 900. * dt + 180.).rem_euclid(360.) - 180.;
            ep = (ep + 300. * dt).clamp(-89., 89.);
            extreme.update_with_inertia(Some([ey, ep]), dt, 2.2);
        }
        let [ex, ey_off] = extreme.linear_offset();
        assert!(ex.abs() <= 0.015 + 1e-6 && ey_off.abs() <= 0.010 + 1e-6);

        // Stopping settles linear_offset cleanly back to [0, 0].
        for _ in 0..60 {
            lag.update(Some([yaw, pitch]), dt);
        }
        let [end_x, end_y] = lag.linear_offset();
        assert!(
            end_x.abs() < 1e-4 && end_y.abs() < 1e-4,
            "linear_offset must settle to 0: [{end_x}, {end_y}]"
        );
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
