//! The last stage of the game mix, ahead of the optional local QA tap.
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};
use kira::{Frame, effect::Effect, info::Info};

pub(super) struct Output {
    master_gain: Arc<AtomicU32>,
}

impl Output {
    pub(super) fn new(master_gain: Arc<AtomicU32>) -> Self {
        Self { master_gain }
    }

    fn apply_master(&self, frame: &mut Frame) {
        let g = f32::from_bits(self.master_gain.load(Ordering::Relaxed));
        let gain = if g.is_finite() { g.clamp(0.0, 1.5) } else { 1.0 };
        frame.left *= gain;
        frame.right *= gain;
    }

    fn protect(frame: &mut Frame) {
        // Stereo-linked soft knee: unity slope at the join and the same gain
        // in both ears. No look-ahead, block boundaries, or per-channel shift.
        if !frame.left.is_finite() {
            frame.left = 0.;
        }
        if !frame.right.is_finite() {
            frame.right = 0.;
        }
        let peak = frame.left.abs().max(frame.right.abs());
        const KNEE: f32 = 0.80;
        const HEADROOM: f32 = 0.16;
        if peak > KNEE {
            let excess = peak - KNEE;
            let target = KNEE + HEADROOM * (excess / (HEADROOM + excess));
            let gain = target / peak;
            frame.left *= gain;
            frame.right *= gain;
        }
    }
}

impl Effect for Output {
    fn process(&mut self, frames: &mut [Frame], _: f64, _: &Info) {
        for frame in frames {
            self.apply_master(frame);
            Self::protect(frame);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_content_is_untouched_and_stereo_peaks_keep_their_balance() {
        for peak in [0., 0.024, 0.32, 0.78, 0.99, 1.08, 1.7094, 4.0, 40.] {
            for sign in [-1., 1.] {
                let mut frame = Frame {
                    left: sign * peak,
                    right: -0.75 * peak,
                };
                let original = frame;
                Output::protect(&mut frame);
                if peak <= 0.78 {
                    assert_eq!((frame.left, frame.right), (original.left, original.right));
                }
                assert!(
                    frame.left.abs() <= 0.961 && frame.right.abs() <= 0.961,
                    "{peak}"
                );
                assert!((frame.left * 0.75 * sign + frame.right).abs() < 0.00001);
            }
        }
    }

    #[test]
    fn output_is_continuous_monotonic_and_safe_on_corrupt_input() {
        let mut prev = 0.;
        for i in 0..=3000 {
            let mut f = Frame::from_mono(i as f32 * 0.001);
            Output::protect(&mut f);
            assert!(f.right >= prev - 0.000001 && f.right <= prev + 0.001001);
            prev = f.right;
        }
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut f = Frame {
                left: bad,
                right: -0.25,
            };
            Output::protect(&mut f);
            assert_eq!((f.left, f.right), (0., -0.25));
        }
    }

    #[test]
    fn master_gain_scales_and_mutes_output_before_limiter() {
        let gain = Arc::new(AtomicU32::new(0.5_f32.to_bits()));
        let out = Output::new(Arc::clone(&gain));
        let mut f = Frame { left: 0.6, right: -0.4 };
        out.apply_master(&mut f);
        assert!((f.left - 0.3).abs() < 1e-5 && (f.right + 0.2).abs() < 1e-5);
        gain.store(0.0_f32.to_bits(), Ordering::Relaxed);
        out.apply_master(&mut f);
        assert_eq!((f.left, f.right), (0.0, 0.0));
    }
}
