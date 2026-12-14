/// Record the previous frame before advancing the next one. Integrating the
/// scripted velocity prevents a long frame from skipping a reversal.
#[derive(Default)]
pub(super) struct SwayReplay {
    t: f64,
    // Render time, camera displacement, relative yaw, bank. Angles in degrees.
    pub(super) rows: Vec<[f32; 4]>,
}

impl SwayReplay {
    fn angle(t: f64) -> f64 {
        16. * t.min(0.5) + 96. * (t - 1.).clamp(0., 1. / 6.) + 720. * (t - 1.5).clamp(0., 0.5)
            - 720. * (t - 2.).clamp(0., 0.5)
    }

    pub(super) fn done(&self) -> bool {
        self.t > 4. || self.rows.len() >= 4096
    }

    pub(super) fn next(&mut self, dt: f32, lag: [f32; 2]) -> f32 {
        if self.done() || !dt.is_finite() || dt <= 0. {
            return 0.;
        }
        let before = Self::angle(self.t);
        if self.t > 0. {
            self.rows
                .push([self.t as f32, before as f32, lag[0], lag[1]]);
        }
        self.t += f64::from(dt);
        (Self::angle(self.t) - before) as f32
    }
}
