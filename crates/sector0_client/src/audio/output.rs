//! The last stage of the game mix, ahead of the optional local QA tap.
use std::f32::consts::TAU;
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};
use kira::{Frame, effect::Effect, info::Info};

const DEFAULT_SAMPLE_RATE_HZ: f32 = 44_100.0;
const CUTOFF_OPEN_HZ: f32 = 20_000.0;
const CUTOFF_COTTON_HZ: f32 = 420.0;
/// Subtle warm low-pass ceiling during adrenaline rush or strong morphine/painkiller analgesia.
const CUTOFF_ADRENALINE_WARM_HZ: f32 = 3_600.0;
const EAR_DUCK_ATTACK_S: f32 = 0.008;
const ADRENALINE_ATTACK_S: f32 = 0.45;
const EAR_DUCK_MIN_RECOVERY_S: f32 = 2.5;
const EAR_DUCK_MAX_RECOVERY_S: f32 = 5.5;
const CUTOFF_RECOVERY_S: f32 = 3.0;

#[inline]
fn target_cutoff_hz(concussion_01: f32) -> f32 {
    let c = if concussion_01.is_finite() {
        concussion_01.clamp(0.0, 1.0)
    } else {
        0.0
    };
    CUTOFF_OPEN_HZ * (CUTOFF_COTTON_HZ / CUTOFF_OPEN_HZ).powf(c)
}

#[inline]
fn target_adrenaline_cutoff_hz(muffle_01: f32) -> f32 {
    let m = if muffle_01.is_finite() {
        muffle_01.clamp(0.0, 1.0)
    } else {
        0.0
    };
    CUTOFF_OPEN_HZ * (CUTOFF_ADRENALINE_WARM_HZ / CUTOFF_OPEN_HZ).powf(m)
}

#[inline]
fn target_ear_duck_gain(concussion_01: f32) -> f32 {
    let c = if concussion_01.is_finite() {
        concussion_01.clamp(0.0, 1.0)
    } else {
        0.0
    };
    // Up to -12 dB (~0.251 linear) at full concussion trauma.
    10.0_f32.powf((-12.0 * c) / 20.0)
}

pub(super) struct Output {
    master_gain: Arc<AtomicU32>,
    concussion_01: Arc<AtomicU32>,
    adrenaline_muffle_01: Arc<AtomicU32>,
    sample_rate_hz: f32,
    cutoff_hz: f32,
    duck_gain: f32,
    lp_l: [f32; 2],
    lp_r: [f32; 2],
}

impl Output {
    #[cfg(test)]
    pub(super) fn new(master_gain: Arc<AtomicU32>) -> Self {
        Self::with_concussion(
            master_gain,
            Arc::new(AtomicU32::new(0.0_f32.to_bits())),
        )
    }

    #[cfg(test)]
    pub(super) fn with_concussion(
        master_gain: Arc<AtomicU32>,
        concussion_01: Arc<AtomicU32>,
    ) -> Self {
        Self::with_effects(
            master_gain,
            concussion_01,
            Arc::new(AtomicU32::new(0.0_f32.to_bits())),
        )
    }

    pub(super) fn with_effects(
        master_gain: Arc<AtomicU32>,
        concussion_01: Arc<AtomicU32>,
        adrenaline_muffle_01: Arc<AtomicU32>,
    ) -> Self {
        Self {
            master_gain,
            concussion_01,
            adrenaline_muffle_01,
            sample_rate_hz: DEFAULT_SAMPLE_RATE_HZ,
            cutoff_hz: CUTOFF_OPEN_HZ,
            duck_gain: 1.0,
            lp_l: [0.0; 2],
            lp_r: [0.0; 2],
        }
    }

    fn apply_master(&self, frame: &mut Frame) {
        let g = f32::from_bits(self.master_gain.load(Ordering::Relaxed));
        let gain = if g.is_finite() { g.clamp(0.0, 1.5) } else { 1.0 };
        frame.left *= gain;
        frame.right *= gain;
    }

    fn apply_cotton_ears(&mut self, frames: &mut [Frame], dt_s: f32) {
        let dt = if dt_s.is_finite() && dt_s > 1e-7 && dt_s < 0.05 {
            dt_s
        } else {
            1.0 / self.sample_rate_hz.max(8_000.0)
        };
        let raw_conc = f32::from_bits(self.concussion_01.load(Ordering::Relaxed));
        let conc = if raw_conc.is_finite() {
            raw_conc.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let raw_adr = f32::from_bits(self.adrenaline_muffle_01.load(Ordering::Relaxed));
        let adr = if raw_adr.is_finite() {
            raw_adr.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let conc_cutoff = target_cutoff_hz(conc);
        let adr_cutoff = target_adrenaline_cutoff_hz(adr);
        let tgt_cutoff = conc_cutoff.min(adr_cutoff);
        let tgt_duck = target_ear_duck_gain(conc);

        let attack_alpha = 1.0 - (-dt / EAR_DUCK_ATTACK_S).exp();
        let adr_attack_alpha = 1.0 - (-dt / ADRENALINE_ATTACK_S).exp();
        let cutoff_recover_alpha = 1.0 - (-dt / CUTOFF_RECOVERY_S).exp();
        let cutoff_down_alpha = if conc_cutoff <= adr_cutoff {
            attack_alpha
        } else {
            adr_attack_alpha
        };

        for frame in frames {
            if !frame.left.is_finite() {
                frame.left = 0.0;
            }
            if !frame.right.is_finite() {
                frame.right = 0.0;
            }

            let cutoff_alpha = if tgt_cutoff < self.cutoff_hz {
                cutoff_down_alpha
            } else {
                cutoff_recover_alpha
            };
            self.cutoff_hz = (self.cutoff_hz + (tgt_cutoff - self.cutoff_hz) * cutoff_alpha)
                .clamp(CUTOFF_COTTON_HZ, CUTOFF_OPEN_HZ);

            let duck_alpha = if tgt_duck < self.duck_gain {
                attack_alpha
            } else {
                // Deeper ear-ducking takes longer to recover (2.5..5.5 s).
                let depth = ((1.0 - self.duck_gain) / 0.75).clamp(0.0, 1.0);
                let rec_tau = EAR_DUCK_MIN_RECOVERY_S
                    + (EAR_DUCK_MAX_RECOVERY_S - EAR_DUCK_MIN_RECOVERY_S) * depth;
                1.0 - (-dt / rec_tau).exp()
            };
            self.duck_gain = (self.duck_gain + (tgt_duck - self.duck_gain) * duck_alpha)
                .clamp(0.20, 1.0);

            // Cascaded 2-pole unconditionally stable backward-Euler LPF (12 dB/oct, zero resonance clicks).
            let g = (TAU * self.cutoff_hz * dt).clamp(0.0, 12.0);
            let a = g / (1.0 + g);
            self.lp_l[0] += (frame.left - self.lp_l[0]) * a;
            self.lp_l[1] += (self.lp_l[0] - self.lp_l[1]) * a;
            self.lp_r[0] += (frame.right - self.lp_r[0]) * a;
            self.lp_r[1] += (self.lp_r[0] - self.lp_r[1]) * a;
            for s in self.lp_l.iter_mut().chain(self.lp_r.iter_mut()) {
                if !s.is_finite() || s.abs() < 1e-24 {
                    *s = 0.0;
                }
            }

            // Bit-transparent when unconcussed while keeping filter state hot to avoid engagement clicks.
            let wet = ((19_950.0 - self.cutoff_hz) / 150.0).clamp(0.0, 1.0);
            if wet > 0.0 {
                frame.left += (self.lp_l[1] - frame.left) * wet;
                frame.right += (self.lp_r[1] - frame.right) * wet;
            }
            frame.left *= self.duck_gain;
            frame.right *= self.duck_gain;
        }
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
    fn init(&mut self, sample_rate: u32, _internal_buffer_size: usize) {
        if sample_rate >= 8_000 {
            self.sample_rate_hz = sample_rate as f32;
        }
    }

    fn on_change_sample_rate(&mut self, sample_rate: u32) {
        if sample_rate >= 8_000 {
            self.sample_rate_hz = sample_rate as f32;
        }
    }

    fn process(&mut self, frames: &mut [Frame], dt: f64, _: &Info) {
        self.apply_cotton_ears(frames, dt as f32);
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

    #[test]
    fn cotton_ears_lpf_cuts_treble_preserves_bass_ducks_and_survives_nan() {
        let sr = 44_100.0_f32;
        let dt = 1.0 / sr;
        let master = Arc::new(AtomicU32::new(1.0_f32.to_bits()));
        let conc = Arc::new(AtomicU32::new(0.85_f32.to_bits()));

        let measure_rms = |freq_hz: f32, conc_val: f32| -> (f32, f32) {
            conc.store(conc_val.to_bits(), Ordering::Relaxed);
            let mut out = Output::with_concussion(Arc::clone(&master), Arc::clone(&conc));
            let n = 8_820usize; // 200 ms -> >20x attack time constant
            let mut buf: Vec<Frame> = (0..n)
                .map(|i| {
                    let s = (TAU * freq_hz * (i as f32 / sr)).sin() * 0.5;
                    Frame::from_mono(s)
                })
                .collect();
            out.apply_cotton_ears(&mut buf, dt);
            let tail = &buf[n / 2..];
            let rms = (tail.iter().map(|f| f.left * f.left).sum::<f32>() / tail.len() as f32).sqrt();
            (rms, out.duck_gain)
        };

        let (bass_dry, duck_dry) = measure_rms(120.0, 0.0);
        let (bass_conc, duck_conc) = measure_rms(120.0, 0.85);
        let (hi_conc, _) = measure_rms(8_000.0, 0.85);

        assert!((duck_dry - 1.0).abs() < 1e-4);
        assert!(duck_conc > 0.25 && duck_conc < 0.40, "expected ~-10.2 dB duck at conc=0.85, got {duck_conc}");
        // Remove ear-duck factor to inspect pure LPF transfer ratio.
        let bass_lpf = bass_conc / (bass_dry * duck_conc);
        let hi_lpf = hi_conc / (bass_dry * duck_conc);
        assert!(bass_lpf > 0.88, "120 Hz bass should pass cleanly: {bass_lpf}");
        assert!(hi_lpf < 0.06, "8 kHz treble must be strongly cut by 2-pole LPF: {hi_lpf}");

        // Recovery after concussion drops back to 0 should be smooth (not instant snap).
        conc.store(1.0_f32.to_bits(), Ordering::Relaxed);
        let mut out = Output::with_concussion(Arc::clone(&master), Arc::clone(&conc));
        let mut settle = vec![Frame::from_mono(0.2); 4_410];
        out.apply_cotton_ears(&mut settle, dt);
        assert!(out.duck_gain < 0.27 && out.cutoff_hz < 450.0);
        conc.store(0.0_f32.to_bits(), Ordering::Relaxed);
        let mut recover = vec![Frame::from_mono(0.2); 22_050]; // 0.5 s
        out.apply_cotton_ears(&mut recover, dt);
        assert!(
            out.duck_gain > 0.27 && out.duck_gain < 0.65,
            "ear-duck recovery should span 2.5..5.5 s, got {} after 0.5 s",
            out.duck_gain
        );

        // Corrupt atomic & corrupt sample frames stay finite.
        conc.store(f32::NAN.to_bits(), Ordering::Relaxed);
        let mut bad = vec![
            Frame { left: f32::NAN, right: f32::INFINITY },
            Frame { left: f32::NEG_INFINITY, right: 0.25 },
            Frame::from_mono(0.1),
        ];
        out.apply_cotton_ears(&mut bad, dt);
        for f in &bad {
            assert!(f.left.is_finite() && f.right.is_finite());
        }
    }

    #[test]
    fn adrenaline_and_morphine_muffle_applies_warm_lpf_without_ear_ducking_and_resets_cleanly() {
        let sr = 44_100.0_f32;
        let dt = 1.0 / sr;
        let master = Arc::new(AtomicU32::new(1.0_f32.to_bits()));
        let conc = Arc::new(AtomicU32::new(0.0_f32.to_bits()));
        let adr = Arc::new(AtomicU32::new(1.0_f32.to_bits()));

        let measure_rms = |freq_hz: f32, adr_val: f32| -> (f32, f32, f32) {
            adr.store(adr_val.to_bits(), Ordering::Relaxed);
            let mut out = Output::with_effects(
                Arc::clone(&master),
                Arc::clone(&conc),
                Arc::clone(&adr),
            );
            // 2.5 s -> >5x ADRENALINE_ATTACK_S so gentle warm LPF reaches steady state.
            let n = 110_250usize;
            let mut buf: Vec<Frame> = (0..n)
                .map(|i| {
                    let s = (TAU * freq_hz * (i as f32 / sr)).sin() * 0.5;
                    Frame::from_mono(s)
                })
                .collect();
            out.apply_cotton_ears(&mut buf, dt);
            let tail = &buf[n - 8_820..];
            let rms =
                (tail.iter().map(|f| f.left * f.left).sum::<f32>() / tail.len() as f32).sqrt();
            (rms, out.duck_gain, out.cutoff_hz)
        };

        let (bass_dry, _, _) = measure_rms(120.0, 0.0);
        let (bass_adr, duck_adr, cutoff_adr) = measure_rms(120.0, 1.0);
        let (mid_adr, _, _) = measure_rms(1_000.0, 1.0);
        let (hi_adr, _, _) = measure_rms(10_000.0, 1.0);

        // No deafening concussion ear-ducking; cutoff settles near warm 3.6 kHz.
        assert!((duck_adr - 1.0).abs() < 1e-4, "duck_adr={duck_adr}");
        assert!(
            (3_400.0..=3_900.0).contains(&cutoff_adr),
            "expected ~3600 Hz warm cutoff, got {cutoff_adr}"
        );
        assert!(bass_adr / bass_dry > 0.95, "bass must pass cleanly");
        assert!(
            mid_adr / bass_dry > 0.80,
            "1 kHz voice clarity must stay strong: {}",
            mid_adr / bass_dry
        );
        assert!(
            hi_adr / bass_dry < 0.25,
            "10 kHz harsh highs should be warmly rolled off: {}",
            hi_adr / bass_dry
        );

        // Reset to 0.0 (death/disconnect) smoothly reopens cutoff back toward 20 kHz, NaN stays safe.
        adr.store(1.0_f32.to_bits(), Ordering::Relaxed);
        let mut out = Output::with_effects(Arc::clone(&master), Arc::clone(&conc), Arc::clone(&adr));
        let mut engage = vec![Frame::from_mono(0.1); 88_200];
        out.apply_cotton_ears(&mut engage, dt);
        assert!(out.cutoff_hz < 4_200.0);
        adr.store(0.0_f32.to_bits(), Ordering::Relaxed);
        let mut recover = vec![Frame::from_mono(0.1); 44_100 * 6];
        out.apply_cotton_ears(&mut recover, dt);
        assert!(
            out.cutoff_hz > 17_000.0,
            "cutoff must reopen after reset, got {}",
            out.cutoff_hz
        );
        adr.store(f32::NAN.to_bits(), Ordering::Relaxed);
        let mut nan_buf = vec![Frame::from_mono(0.2); 64];
        out.apply_cotton_ears(&mut nan_buf, dt);
        assert!(nan_buf.iter().all(|f| f.left.is_finite() && f.right.is_finite()));
    }
}
