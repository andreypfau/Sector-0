use crate::{AUDIO_FRAME_SAMPLES, AUDIO_SAMPLE_RATE_HZ};

/// Fisher–Yates bag shuffler that guarantees no track repeats consecutively across bag boundaries.
#[derive(Debug, Clone)]
pub struct NonRepeatingShuffler {
    track_count: usize,
    queue: Vec<usize>,
    last_track_idx: Option<usize>,
    rng_state: u64,
}

impl NonRepeatingShuffler {
    pub fn new(track_count: usize, seed: u64) -> Self {
        let rng_state = if seed == 0 {
            0x9E37_79B9_7F4A_7C15
        } else {
            seed
        };
        Self {
            track_count,
            queue: Vec::with_capacity(track_count),
            last_track_idx: None,
            rng_state,
        }
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.rng_state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng_state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    pub fn next_index(&mut self) -> Option<usize> {
        if self.track_count == 0 {
            return None;
        }
        if self.track_count == 1 {
            self.last_track_idx = Some(0);
            return Some(0);
        }
        if self.queue.is_empty() {
            let mut bag: Vec<usize> = (0..self.track_count).collect();
            for i in (1..bag.len()).rev() {
                let j = (self.next_u64() as usize) % (i + 1);
                bag.swap(i, j);
            }
            // Pop draws from the tail, so ensure bag.last() != last_track_idx across refills.
            if let (Some(prev), Some(&first)) = (self.last_track_idx, bag.last())
                && prev == first
            {
                let last_pos = bag.len() - 1;
                let swap_idx = (self.next_u64() as usize) % last_pos;
                bag.swap(last_pos, swap_idx);
            }
            self.queue = bag;
        }
        let next = self.queue.pop()?;
        self.last_track_idx = Some(next);
        Some(next)
    }
}

/// Synthetic neutral 16 kHz beacon generator used when `radio_stations/88.0/` has no tracks.
#[derive(Debug, Clone, Default)]
pub struct BeaconGenerator {
    sample_idx: u64,
}

impl BeaconGenerator {
    pub const fn new() -> Self {
        Self { sample_idx: 0 }
    }

    pub fn next_frame(&mut self) -> [i16; AUDIO_FRAME_SAMPLES] {
        const PERIOD_SAMPLES: u64 = (AUDIO_SAMPLE_RATE_HZ as u64 * 7) / 2; // 3.5 s
        const CALLSIGN_SAMPLES: u64 = 5_760; // 0.36 s
        const TICK_PERIOD_SAMPLES: u64 = 14_000; // 0.875 s
        const TICK_LEN_SAMPLES: u64 = 240; // 15 ms

        let mut out = [0i16; AUDIO_FRAME_SAMPLES];
        let sr = AUDIO_SAMPLE_RATE_HZ as f64;
        for sample in &mut out {
            let pos = self.sample_idx % PERIOD_SAMPLES;
            let t = (self.sample_idx as f64) / sr;
            let mut val = 0.0_f64;

            if pos < CALLSIGN_SAMPLES {
                let fade = if pos < 320 {
                    pos as f64 / 320.0
                } else if pos + 320 > CALLSIGN_SAMPLES {
                    (CALLSIGN_SAMPLES - pos) as f64 / 320.0
                } else {
                    1.0
                };
                let freq = if pos < CALLSIGN_SAMPLES / 2 {
                    880.0
                } else {
                    1_100.0
                };
                val += (2.0 * std::f64::consts::PI * freq * t).sin() * 9_000.0 * fade;
            } else {
                let tick_pos = pos % TICK_PERIOD_SAMPLES;
                if tick_pos < TICK_LEN_SAMPLES {
                    let env = 1.0 - (tick_pos as f64 / TICK_LEN_SAMPLES as f64);
                    val += (2.0 * std::f64::consts::PI * 1_760.0 * t).sin() * 2_400.0 * env;
                }
            }

            *sample = val.round().clamp(i16::MIN as f64, i16::MAX as f64) as i16;
            self.sample_idx = self.sample_idx.wrapping_add(1);
        }
        out
    }
}
