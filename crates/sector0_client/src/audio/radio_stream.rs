use std::collections::{HashMap, VecDeque};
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
/// Upper bound on concurrent radio stream slots to prevent unbounded memory growth.
const MAX_ACTIVE_STREAMS: usize = 16;
/// Prune idle drained stream channels after ~0.33 s of silence at 48 kHz.
const MAX_IDLE_OUTPUT_FRAMES: usize = 16_000;

/// Per-speaker stream key: `(receiver_kind, receiver_id, stream_id)`.
pub type RadioStreamKey = (u8, u32, u32);

struct SharedStreamQueue {
    samples: VecDeque<f32>,
    sample_rate_hz: f64,
}

impl SharedStreamQueue {
    fn new(sample_rate_hz: f64) -> Self {
        Self {
            samples: VecDeque::with_capacity(MAX_RING_SAMPLES),
            sample_rate_hz,
        }
    }

    fn trim_overflow(&mut self) {
        if self.samples.len() > MAX_RING_SAMPLES {
            let drop_n = self.samples.len().saturating_sub(TRIM_TARGET_SAMPLES);
            self.samples.drain(..drop_n);
        }
    }
}

struct SharedMixer {
    streams: HashMap<RadioStreamKey, SharedStreamQueue>,
    clear_requested: bool,
}

impl SharedMixer {
    fn new() -> Self {
        Self {
            streams: HashMap::new(),
            clear_requested: false,
        }
    }

    fn queue_mut(&mut self, stream_key: RadioStreamKey, rate_hz: f64) -> Option<&mut SharedStreamQueue> {
        if !self.streams.contains_key(&stream_key) && self.streams.len() >= MAX_ACTIVE_STREAMS {
            return None;
        }
        let queue = self
            .streams
            .entry(stream_key)
            .or_insert_with(|| SharedStreamQueue::new(rate_hz));
        queue.sample_rate_hz = rate_hz;
        Some(queue)
    }
}

struct CloseGuard(Arc<AtomicBool>);

impl Drop for CloseGuard {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Producer handle kept on the game thread to feed decoded radio PCM frames into
/// one continuous multi-stream Kira mixer instead of spawning disjoint 40 ms clips.
#[derive(Clone)]
pub struct RadioPcmHandle {
    shared: Arc<Mutex<SharedMixer>>,
    _close: Arc<CloseGuard>,
}

impl RadioPcmHandle {
    /// Pushes pre-scaled `f32` samples for a specific `(receiver_kind, receiver_id, stream_id)`
    /// speaker stream so multiple concurrent speakers mix simultaneously instead of concatenating.
    pub fn push_stream_samples(&self, stream_key: (u8, u32, u32), samples: &[f32]) {
        if samples.is_empty() {
            return;
        }
        let Ok(mut mixer) = self.shared.lock() else {
            return;
        };
        let Some(queue) = mixer.queue_mut(stream_key, f64::from(AUDIO_SAMPLE_RATE_HZ)) else {
            return;
        };
        for &s in samples {
            let safe = if s.is_finite() {
                s.clamp(-4.0, 4.0)
            } else {
                0.0
            };
            queue.samples.push_back(safe);
        }
        queue.trim_overflow();
    }

    /// Backward-compatible single-stream `f32` push delegating to stream key `(0, 0, 0)`.
    pub fn push_samples(&self, samples: &[f32]) {
        self.push_stream_samples((0, 0, 0), samples);
    }

    /// Pushes `i16` PCM frames at `sample_rate_hz` scaled by `gain` into a keyed stream queue.
    pub fn push_stream(
        &self,
        stream_key: (u8, u32, u32),
        samples: &[i16],
        sample_rate_hz: u32,
        gain: f32,
    ) {
        if samples.is_empty() {
            return;
        }
        let Ok(mut mixer) = self.shared.lock() else {
            return;
        };
        let rate = sample_rate_hz.max(u32::from(AUDIO_SAMPLE_RATE_HZ));
        let Some(queue) = mixer.queue_mut(stream_key, f64::from(rate)) else {
            return;
        };
        let safe_gain = if gain.is_finite() {
            gain.clamp(0.0, 2.0)
        } else {
            0.0
        };
        let scale = safe_gain / 32768.0;
        for &s in samples {
            queue.samples.push_back(f32::from(s) * scale);
        }
        queue.trim_overflow();
    }

    /// Backward-compatible single-stream `i16` push delegating to stream key `(0, 0, 0)`.
    pub fn push(&self, samples: &[i16], sample_rate_hz: u32, gain: f32) {
        self.push_stream((0, 0, 0), samples, sample_rate_hz, gain);
    }

    /// Flushes all pending and active radio streams (e.g. on disconnect).
    pub fn clear(&self) {
        if let Ok(mut mixer) = self.shared.lock() {
            mixer.streams.clear();
            mixer.clear_requested = true;
        }
    }
}

pub struct RadioPcmStreamData;

impl SoundData for RadioPcmStreamData {
    type Error = std::convert::Infallible;
    type Handle = RadioPcmHandle;

    fn into_sound(self) -> Result<(Box<dyn Sound>, Self::Handle), Self::Error> {
        let shared = Arc::new(Mutex::new(SharedMixer::new()));
        let closed = Arc::new(AtomicBool::new(false));
        let handle = RadioPcmHandle {
            shared: Arc::clone(&shared),
            _close: Arc::new(CloseGuard(Arc::clone(&closed))),
        };
        let sound = RadioPcmSound {
            shared,
            closed,
            channels: HashMap::new(),
        };
        Ok((Box::new(sound), handle))
    }
}

struct StreamChannel {
    local: VecDeque<f32>,
    sample_rate_hz: f64,
    primed: bool,
    phase: f64,
    prev: f32,
    curr: f32,
    last_out: f32,
    fade_env: f32,
    fading_out: bool,
    idle_frames: usize,
}

impl StreamChannel {
    fn new(sample_rate_hz: f64) -> Self {
        Self {
            local: VecDeque::with_capacity(MAX_RING_SAMPLES),
            sample_rate_hz,
            primed: false,
            phase: 0.0,
            prev: 0.0,
            curr: 0.0,
            last_out: 0.0,
            fade_env: 0.0,
            fading_out: false,
            idle_frames: 0,
        }
    }

    fn next_sample(&mut self, dt: f64, fade_step: f32) -> f32 {
        let step = (self.sample_rate_hz * dt).clamp(0.05, 4.0);
        if !self.primed {
            if self.local.len() >= PRIME_SAMPLES {
                self.primed = true;
                self.fading_out = false;
                self.idle_frames = 0;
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
                return sample;
            } else {
                self.idle_frames = self.idle_frames.saturating_add(1);
                return 0.0;
            }
        }

        let frac = self.phase as f32;
        let raw = self.prev + (self.curr - self.prev) * frac;
        self.fade_env = (self.fade_env + fade_step).min(1.0);
        let sample = raw * self.fade_env;
        self.last_out = sample;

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
        sample
    }

    fn is_idle_for_prune(&self) -> bool {
        !self.primed
            && !self.fading_out
            && self.local.is_empty()
            && self.idle_frames >= MAX_IDLE_OUTPUT_FRAMES
    }
}

/// C1-continuous soft-knee limiter keeping summed multi-speaker radio audio cleanly inside `[-1.0, 1.0]`.
#[inline]
fn soft_clip_radio(x: f32) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    const KNEE: f32 = 0.75;
    let a = x.abs();
    if a <= KNEE {
        x
    } else {
        let headroom = 1.0 - KNEE;
        x.signum() * (KNEE + headroom * ((a - KNEE) / headroom).tanh())
    }
}

struct RadioPcmSound {
    shared: Arc<Mutex<SharedMixer>>,
    closed: Arc<AtomicBool>,
    channels: HashMap<RadioStreamKey, StreamChannel>,
}

impl RadioPcmSound {
    fn drain_shared(&mut self) {
        let Ok(mut mixer) = self.shared.try_lock() else {
            return;
        };
        if mixer.clear_requested {
            self.channels.clear();
            mixer.clear_requested = false;
        }
        for (&key, queue) in &mut mixer.streams {
            if queue.samples.is_empty() {
                continue;
            }
            if !self.channels.contains_key(&key) && self.channels.len() >= MAX_ACTIVE_STREAMS {
                queue.samples.clear();
                continue;
            }
            let ch = self
                .channels
                .entry(key)
                .or_insert_with(|| StreamChannel::new(queue.sample_rate_hz));
            ch.sample_rate_hz = queue.sample_rate_hz;
            ch.idle_frames = 0;
            while let Some(s) = queue.samples.pop_front() {
                if ch.local.len() >= MAX_RING_SAMPLES {
                    let drop_n = ch.local.len().saturating_sub(TRIM_TARGET_SAMPLES);
                    ch.local.drain(..drop_n);
                }
                ch.local.push_back(s);
            }
        }
        mixer.streams.retain(|_, q| !q.samples.is_empty());
    }

    fn process_samples(&mut self, out: &mut [Frame], dt: f64) {
        let fade_step = (dt as f32 / FADE_TIME_S).clamp(0.001, 1.0);
        for frame in out.iter_mut() {
            let mut sum = 0.0_f32;
            for ch in self.channels.values_mut() {
                sum += ch.next_sample(dt, fade_step);
            }
            *frame = Frame::from_mono(soft_clip_radio(sum));
        }
        self.channels.retain(|_, ch| !ch.is_idle_for_prune());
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
        self.closed.load(Ordering::Relaxed)
            && self
                .channels
                .values()
                .all(|ch| ch.local.is_empty() && !ch.fading_out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kira::AudioManager;
    use kira::AudioManagerSettings;
    use kira::backend::mock::{MockBackend, MockBackendSettings};

    fn new_test_pair() -> (RadioPcmSound, RadioPcmHandle) {
        let shared = Arc::new(Mutex::new(SharedMixer::new()));
        let closed = Arc::new(AtomicBool::new(false));
        let handle = RadioPcmHandle {
            shared: Arc::clone(&shared),
            _close: Arc::new(CloseGuard(Arc::clone(&closed))),
        };
        let sound = RadioPcmSound {
            shared,
            closed,
            channels: HashMap::new(),
        };
        (sound, handle)
    }

    #[test]
    fn continuous_stream_resamples_without_clicks_and_fades_on_underrun() {
        let (mut sound, handle) = new_test_pair();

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
        let len = handle
            .shared
            .lock()
            .unwrap()
            .streams
            .get(&(0, 0, 0))
            .map_or(0, |q| q.samples.len());
        assert!(len <= TRIM_TARGET_SAMPLES, "ring grew too large: {len}");
    }

    #[test]
    fn concurrent_streams_mix_simultaneously_with_soft_clipping_and_no_concatenation() {
        let (mut sound, handle) = new_test_pair();
        // Push two simultaneous 160 ms (2560 samples at 16 kHz) streams on distinct keys.
        let mut stream_a = Vec::with_capacity(2560);
        let mut stream_b = Vec::with_capacity(2560);
        for i in 0..2560 {
            let t = i as f32 / 16_000.0;
            stream_a.push((std::f32::consts::TAU * 350.0 * t).sin() * 0.65);
            stream_b.push((std::f32::consts::TAU * 620.0 * t).sin() * 0.65);
        }
        handle.push_stream_samples((1, 0, 101), &stream_a);
        handle.push_stream_samples((2, 7, 202), &stream_b);
        sound.drain_shared();

        // Render 220 ms at 48 kHz (10,560 frames). Sequential concatenation would last ~320 ms (15,360 frames).
        let mut frames = vec![Frame::ZERO; 10_560];
        sound.process_samples(&mut frames, 1.0 / 48_000.0);
        let rendered: Vec<f32> = frames.iter().map(|f| f.left).collect();

        let peak = rendered.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        // Both 0.65 waves add constructively above 0.65, yet soft clipping keeps output strictly in [-1.0, 1.0].
        assert!(
            peak > 0.85 && peak <= 1.0,
            "expected constructive mix soft-clipped within (0.85, 1.0], got peak={peak}"
        );
        assert!(
            rendered.iter().all(|s| s.is_finite() && (-1.0..=1.0).contains(s)),
            "all mixed radio samples must stay finite and within [-1.0, 1.0]"
        );
        // Smoothness check: no harsh clicks or hard-clip discontinuities.
        let max_diff = rendered
            .windows(2)
            .fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
        assert!(max_diff < 0.12, "mixed stream jump too sharp: {max_diff}");
        // Both streams finished together around 160 ms (~7680 frames + 4 ms fade), NOT concatenated to 320 ms.
        assert!(
            rendered[9000..].iter().all(|s| s.abs() < 1e-5),
            "concurrent streams concatenated instead of mixing simultaneously"
        );

        // Backward-compatible push_samples delegates to (0, 0, 0) and survives NaN/Inf.
        handle.push_samples(&[f32::NAN, f32::INFINITY, 0.25]);
        let default_len = handle
            .shared
            .lock()
            .unwrap()
            .streams
            .get(&(0, 0, 0))
            .map_or(0, |q| q.samples.len());
        assert_eq!(default_len, 3);
    }
}
