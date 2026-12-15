use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use kira::Frame;
use kira::info::Info;
use kira::sound::{Sound, SoundData};
use sector0_radio::AUDIO_SAMPLE_RATE_HZ;

/// Target jitter cushion before playback starts (80 ms = two 40 ms UDP frames).
const PRIME_SAMPLES: usize = 1280;
/// Trim ring buffer back to 160 ms if producer drifts ahead above 320 ms.
const MAX_RING_SAMPLES: usize = 5120;
const TRIM_TARGET_SAMPLES: usize = 2560;
/// 4 ms linear fade at 16 kHz source rate prevents clicks on prime and underrun.
const FADE_TIME_S: f32 = 0.004;

struct SharedRing {
    samples: VecDeque<f32>,
    sample_rate_hz: f64,
}

impl SharedRing {
    fn new() -> Self {
        Self {
            samples: VecDeque::with_capacity(MAX_RING_SAMPLES),
            sample_rate_hz: f64::from(AUDIO_SAMPLE_RATE_HZ),
        }
    }
}

/// Producer handle kept on the game thread to feed decoded radio PCM frames into
/// one continuous Kira stream instead of spawning disjoint 40 ms static clips.
pub(super) struct RadioPcmHandle {
    shared: Arc<Mutex<SharedRing>>,
    closed: Arc<AtomicBool>,
}

impl RadioPcmHandle {
    pub(super) fn push(&self, samples: &[i16], sample_rate_hz: u32, gain: f32) {
        if samples.is_empty() {
            return;
        }
        let Ok(mut ring) = self.shared.lock() else {
            return;
        };
        let rate = sample_rate_hz.max(u32::from(AUDIO_SAMPLE_RATE_HZ));
        ring.sample_rate_hz = f64::from(rate);
        let safe_gain = if gain.is_finite() {
            gain.clamp(0.0, 2.0)
        } else {
            0.0
        };
        let scale = safe_gain / 32768.0;
        for &s in samples {
            ring.samples.push_back(f32::from(s) * scale);
        }
        if ring.samples.len() > MAX_RING_SAMPLES {
            let drop_n = ring.samples.len().saturating_sub(TRIM_TARGET_SAMPLES);
            ring.samples.drain(..drop_n);
        }
    }
}

impl Drop for RadioPcmHandle {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Relaxed);
    }
}

pub(super) struct RadioPcmStreamData;

impl SoundData for RadioPcmStreamData {
    type Error = std::convert::Infallible;
    type Handle = RadioPcmHandle;

    fn into_sound(self) -> Result<(Box<dyn Sound>, Self::Handle), Self::Error> {
        let shared = Arc::new(Mutex::new(SharedRing::new()));
        let closed = Arc::new(AtomicBool::new(false));
        let handle = RadioPcmHandle {
            shared: Arc::clone(&shared),
            closed: Arc::clone(&closed),
        };
        let sound = RadioPcmSound {
            shared,
            closed,
            local: VecDeque::with_capacity(MAX_RING_SAMPLES),
            sample_rate_hz: f64::from(AUDIO_SAMPLE_RATE_HZ),
            primed: false,
            phase: 0.0,
            prev: 0.0,
            curr: 0.0,
            last_out: 0.0,
            fade_env: 0.0,
            fading_out: false,
        };
        Ok((Box::new(sound), handle))
    }
}

struct RadioPcmSound {
    shared: Arc<Mutex<SharedRing>>,
    closed: Arc<AtomicBool>,
    local: VecDeque<f32>,
    sample_rate_hz: f64,
    primed: bool,
    phase: f64,
    prev: f32,
    curr: f32,
    last_out: f32,
    fade_env: f32,
    fading_out: bool,
}

impl RadioPcmSound {
    fn drain_shared(&mut self) {
        let Ok(mut ring) = self.shared.try_lock() else {
            return;
        };
        self.sample_rate_hz = ring.sample_rate_hz;
        while let Some(s) = ring.samples.pop_front() {
            if self.local.len() >= MAX_RING_SAMPLES {
                let drop_n = self.local.len().saturating_sub(TRIM_TARGET_SAMPLES);
                self.local.drain(..drop_n);
            }
            self.local.push_back(s);
        }
    }
    fn process_samples(&mut self, out: &mut [Frame], dt: f64) {
        let step = (self.sample_rate_hz * dt).clamp(0.05, 4.0);
        let fade_step = (dt as f32 / FADE_TIME_S).clamp(0.001, 1.0);

        for frame in out.iter_mut() {
            if !self.primed {
                if self.local.len() >= PRIME_SAMPLES {
                    self.primed = true;
                    self.fading_out = false;
                    self.phase = 0.0;
                    self.prev = self.local.pop_front().unwrap_or(0.0);
                    self.curr = self.local.pop_front().unwrap_or(self.prev);
                    self.fade_env = 0.0;
                } else if self.fading_out {
                    self.fade_env = (self.fade_env - fade_step).max(0.0);
                    let sample = self.last_out * self.fade_env;
                    if self.fade_env <= 0.0 {
                        self.fading_out = false;
                        self.last_out = 0.0;
                    }
                    *frame = Frame::from_mono(sample);
                    continue;
                } else {
                    *frame = Frame::ZERO;
                    continue;
                }
            }

            let frac = self.phase as f32;
            let raw = self.prev + (self.curr - self.prev) * frac;
            self.fade_env = (self.fade_env + fade_step).min(1.0);
            let sample = raw * self.fade_env;
            self.last_out = sample;
            *frame = Frame::from_mono(sample);

            self.phase += step;
            while self.phase >= 1.0 {
                self.phase -= 1.0;
                if let Some(next) = self.local.pop_front() {
                    self.prev = self.curr;
                    self.curr = next;
                } else {
                    self.primed = false;
                    self.fading_out = self.last_out.abs() > 1e-4;
                    self.fade_env = 1.0;
                    self.phase = 0.0;
                    break;
                }
            }
        }
    }
}

impl Sound for RadioPcmSound {
    fn on_start_processing(&mut self) {
        self.drain_shared();
    }

    fn process(&mut self, out: &mut [Frame], dt: f64, _info: &Info) {
        self.process_samples(out, dt);
    }

    fn finished(&self) -> bool {
        self.closed.load(Ordering::Relaxed) && self.local.is_empty() && !self.fading_out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kira::AudioManager;
    use kira::AudioManagerSettings;
    use kira::backend::mock::{MockBackend, MockBackendSettings};

    #[test]
    fn continuous_stream_resamples_without_clicks_and_fades_on_underrun() {
        let shared = Arc::new(Mutex::new(SharedRing::new()));
        let closed = Arc::new(AtomicBool::new(false));
        let handle = RadioPcmHandle {
            shared: Arc::clone(&shared),
            closed: Arc::clone(&closed),
        };
        let mut sound = RadioPcmSound {
            shared,
            closed,
            local: VecDeque::with_capacity(MAX_RING_SAMPLES),
            sample_rate_hz: f64::from(AUDIO_SAMPLE_RATE_HZ),
            primed: false,
            phase: 0.0,
            prev: 0.0,
            curr: 0.0,
            last_out: 0.0,
            fade_env: 0.0,
            fading_out: false,
        };

        // Push four 40 ms frames of a smooth 400 Hz sine wave at 16 kHz.
        let mut idx = 0usize;
        for _ in 0..4 {
            let mut chunk = Vec::with_capacity(640);
            for _ in 0..640 {
                let phase = idx as f32 * std::f32::consts::TAU * 400.0 / 16_000.0;
                chunk.push((phase.sin() * 16_000.0) as i16);
                idx += 1;
            }
            handle.push(&chunk, 16_000, 1.0);
        }

        // Render 200 ms at 48 kHz (9600 frames = 160 ms audio + 40 ms underrun tail).
        sound.drain_shared();
        let mut frames = vec![Frame::ZERO; 9600];
        sound.process_samples(&mut frames, 1.0 / 48_000.0);
        let rendered: Vec<f32> = frames.iter().map(|f| f.left).collect();

        let peak = rendered.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(peak > 0.4, "expected audible sine output, peak={peak}");
        // Adjacent samples at 48 kHz for a 400 Hz tone should never jump sharply.
        let max_diff = rendered
            .windows(2)
            .fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
        assert!(
            max_diff < 0.08,
            "detected discontinuity/click in radio stream: max_diff={max_diff}"
        );
        // After underrun fade-out, stream returns cleanly to silence.
        assert!(
            rendered[9000..].iter().all(|s| s.abs() < 1e-5),
            "expected clean silence after underrun fade"
        );

        // Also smoke-test Kira backend registration.
        let mut mgr = AudioManager::<MockBackend>::new(AudioManagerSettings {
            backend_settings: MockBackendSettings { sample_rate: 48_000 },
            ..Default::default()
        })
        .unwrap();
        let h = mgr.play(RadioPcmStreamData).unwrap();
        h.push(&[0i16; 640], 16_000, 1.0);
        mgr.backend_mut().on_start_processing();
        mgr.backend_mut().process();
    }

    #[test]
    fn overflow_caps_latency_ring_size() {
        let (_, handle) = RadioPcmStreamData.into_sound().unwrap();
        let burst = vec![1000i16; MAX_RING_SAMPLES * 2];
        handle.push(&burst, 16_000, 1.0);
        let len = handle.shared.lock().unwrap().samples.len();
        assert!(len <= TRIM_TARGET_SAMPLES, "ring grew too large: {len}");
    }
}
