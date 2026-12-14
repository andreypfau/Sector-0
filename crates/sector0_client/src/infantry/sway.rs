//! Camera-relative visual lag of a held object. Only the displayed pose changes.
#[derive(Default)]
pub struct LookLag {
    previous: Option<[f32; 2]>,
    offset: [f32; 2],
    velocity: [f32; 2],
}

impl LookLag {
    pub(super) fn update(&mut self, current: Option<[f32; 2]>, dt: f32) -> [f32; 2] {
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
            return self.offset;
        }
        // Exact solution of a critically damped spring with constant target
        // over dt. Slow turns have half the old central slope. Only very fast
        // turns approach the extended visual limit.
        let omega = 28.0_f32;
        let decay = (-omega * dt).exp();
        for (i, max) in [5.85_f32, 4.55].into_iter().enumerate() {
            let target = -max * (delta[i] / (dt * 395.)).tanh();
            let x = self.offset[i] - target;
            let v = self.velocity[i] + omega * x;
            self.offset[i] = target + (x + v * dt) * decay;
            self.velocity[i] = (self.velocity[i] - omega * v * dt) * decay;
        }
        self.offset
    }
}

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
