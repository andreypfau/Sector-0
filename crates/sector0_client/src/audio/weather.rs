//! Long-range lightning thunder acoustics (up to 1,250 m with physical speed-of-sound delay
//! and air-absorption filtering) plus procedural blizzard wind & rain ambience with shelter muffling.
use std::sync::Arc;
use std::time::Duration;

use bevy::prelude::*;
use kira::effect::filter::{FilterBuilder, FilterHandle};
use kira::sound::static_sound::{StaticSoundData, StaticSoundHandle, StaticSoundSettings};
use kira::track::{TrackBuilder, TrackHandle};
use kira::{AudioManager, Decibels, DefaultBackend, Frame, Panning, Tween};
use mcrs_minecraft_client_world::joined_game::JoinedGame;
use mcrs_minecraft_network::client::ConnectionEnded;

use super::{
    AudioMetrics, KiraAudioState, ballistics, linear_gain_to_db, listener, load_or_cache_clip,
    propagation, safe_playback_rate,
};
use crate::render::atmosphere::{LightningStrikeEvent, Sector0AtmosphereState};
use crate::render::vfx_pass::rain::Roofs;
use crate::tactical::physics::SPEED_OF_SOUND_MPS;

const SAMPLE_RATE: u32 = 44_100;
/// Maximum audible thunder propagation distance in blocks (metres).
pub const THUNDER_MAX_RANGE_M: f32 = 1_250.0;
pub(crate) const THUNDER_CRACK_CLIP: &str = "artillery/impact_heavy.ogg";
pub(crate) const THUNDER_ROLL_CLIP: &str = "artillery/impact_heavy_2.ogg";
const WIND_MAX_GAIN: f32 = 0.25;
const RAIN_MAX_GAIN: f32 = 0.22;

#[derive(Clone, Copy, Debug)]
pub struct ThunderAcoustics {
    pub delay_s: f32,
    pub crack_gain: f32,
    pub roll_gain: f32,
    pub crack_cutoff_hz: f64,
    pub roll_cutoff_hz: f64,
    pub pan_scale: f32,
    pub rate: f32,
}

/// Computes physical speed-of-sound delay, crack/roll gains, air-absorption lowpass cutoffs,
/// and shelter/cab muffling for a lightning strike at `distance_m`.
#[must_use]
pub fn thunder_acoustics(
    distance_m: f32,
    sheltered: bool,
    seated: bool,
) -> Option<ThunderAcoustics> {
    if !distance_m.is_finite() || distance_m < 0.0 || distance_m > THUNDER_MAX_RANGE_M {
        return None;
    }
    let delay_s = (distance_m / SPEED_OF_SOUND_MPS).clamp(0.0, 4.0);
    let far_fade = (1.0 - (distance_m / THUNDER_MAX_RANGE_M).powi(3)).clamp(0.0, 1.0);
    if far_fade <= 0.001 {
        return None;
    }
    // Sharp whip-crack dominates close strikes (<150 m) and dissipates by ~260 m.
    let crack_env = (1.0 - (distance_m / 260.0)).clamp(0.0, 1.0).powi(2)
        / (1.0 + (distance_m / 48.0).powf(1.55));
    // Deep rolling thunder propagates far across the open sky (clearly audible at 800-1150 m).
    let roll_env = far_fade / (1.0 + (distance_m / 185.0).powf(1.12));

    let shelter_crack = if seated {
        0.52
    } else if sheltered {
        0.66
    } else {
        1.0
    };
    let shelter_roll = if seated {
        0.72
    } else if sheltered {
        0.84
    } else {
        1.0
    };
    let shelter_cutoff = if seated {
        0.30
    } else if sheltered {
        0.46
    } else {
        1.0
    };

    // Progressive atmospheric high-frequency absorption with distance.
    let air_crack = 16_800.0 / (1.0 + (distance_m / 55.0).powf(1.25));
    let air_roll = 9_500.0 / (1.0 + (distance_m / 115.0).powf(1.38));

    let crack_cutoff_hz = f64::from((air_crack * shelter_cutoff).clamp(320.0, 16_800.0));
    let roll_cutoff_hz = f64::from((air_roll * shelter_cutoff).clamp(240.0, 9_500.0));
    // Distant horizon thunder widens and wraps around the sky instead of hard-panning to one ear.
    let pan_scale = (1.0 - (distance_m / 900.0) * 0.55).clamp(0.35, 1.0);
    // Pitched-down real heavy-impact layers sit naturally in 0.38..=0.62 thunder pitch band.
    let rate = (0.58 - (distance_m / THUNDER_MAX_RANGE_M) * 0.12).clamp(0.44, 0.60);

    Some(ThunderAcoustics {
        delay_s,
        crack_gain: (crack_env * 0.96 * shelter_crack).clamp(0.0, 1.1),
        roll_gain: (roll_env * 0.92 * shelter_roll).clamp(0.0, 1.05),
        crack_cutoff_hz,
        roll_cutoff_hz,
        pan_scale,
        rate,
    })
}

struct WeatherLoopChannel {
    _track: TrackHandle,
    sound: StaticSoundHandle,
    filter: FilterHandle,
}

impl WeatherLoopChannel {
    fn start(
        manager: &mut AudioManager<DefaultBackend>,
        data: &StaticSoundData,
        cutoff_hz: f64,
    ) -> Result<Self, String> {
        let mut builder = TrackBuilder::new()
            .sound_capacity(1)
            .persist_until_sounds_finish(true);
        let filter = builder.add_effect(FilterBuilder::new().cutoff(cutoff_hz));
        let mut track = manager.add_sub_track(builder).map_err(|e| e.to_string())?;
        let sound = track
            .play(data.loop_region(..).volume(Decibels(-60.0)))
            .map_err(|e| e.to_string())?;
        Ok(Self {
            _track: track,
            sound,
            filter,
        })
    }

    fn apply(&mut self, gain: f32, cutoff_hz: f64, rate: f32) {
        let tween = Tween {
            duration: Duration::from_millis(90),
            ..Default::default()
        };
        self.sound
            .set_volume(Decibels(linear_gain_to_db(gain)), tween);
        self.sound.set_playback_rate(safe_playback_rate(rate), tween);
        self.filter.set_cutoff(cutoff_hz, tween);
    }
}

impl Drop for WeatherLoopChannel {
    fn drop(&mut self) {
        self.sound.stop(Tween {
            duration: Duration::from_millis(80),
            ..Default::default()
        });
    }
}

struct SynthesizedWeatherClips {
    blizzard_wind: StaticSoundData,
    rain_storm: StaticSoundData,
}

#[derive(Default)]
pub(super) struct WeatherAudio {
    clips: Option<SynthesizedWeatherClips>,
    wind_loop: Option<WeatherLoopChannel>,
    rain_loop: Option<WeatherLoopChannel>,
    strike_seq: u32,
}

impl WeatherAudio {
    fn ensure_clips(&mut self) -> &SynthesizedWeatherClips {
        self.clips.get_or_insert_with(|| SynthesizedWeatherClips {
            blizzard_wind: synth_blizzard_wind_loop(),
            rain_storm: synth_rain_storm_loop(),
        })
    }

    pub(super) fn stop_loops(&mut self) {
        self.wind_loop = None;
        self.rain_loop = None;
    }
}

struct XorRng(u64);
impl XorRng {
    fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }
    fn next_f32(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        ((x >> 40) as f32 / ((1u32 << 24) as f32)) * 2.0 - 1.0
    }
}

fn synth_clip(frames: Vec<Frame>) -> StaticSoundData {
    StaticSoundData {
        sample_rate: SAMPLE_RATE,
        frames: Arc::from(frames),
        settings: StaticSoundSettings::new(),
        slice: None,
    }
}

/// Seamless 4.0 s stereo soft blizzard wind loop (crossfaded tail->head so loop seam is zero).
fn synth_blizzard_wind_loop() -> StaticSoundData {
    let n = (SAMPLE_RATE as f32 * 4.0) as usize;
    let xfade = (SAMPLE_RATE as f32 * 0.35) as usize;
    let total = n + xfade;
    let mut rng_l = XorRng::new(0x5E0_9011);
    let mut rng_r = XorRng::new(0x5E0_9012);
    let mut raw = Vec::with_capacity(total);
    let mut lp_l = 0.0_f32;
    let mut lp_r = 0.0_f32;
    let mut bp_y1_l = 0.0_f32;
    let mut bp_y2_l = 0.0_f32;
    let mut bp_y1_r = 0.0_f32;
    let mut bp_y2_r = 0.0_f32;
    let sr = SAMPLE_RATE as f32;

    for i in 0..total {
        let t = i as f32 / sr;
        let wl = rng_l.next_f32();
        let wr = rng_r.next_f32();
        lp_l += (wl - lp_l) * 0.055;
        lp_r += (wr - lp_r) * 0.055;

        // Gentle wind resonance around 290..540 Hz without harsh metallic whistling.
        let w = std::f32::consts::TAU * (t / 4.0);
        let f_l = 320.0 + 135.0 * w.sin() + 45.0 * (2.0 * w + 0.9).cos();
        let f_r = 345.0 + 125.0 * (w + 0.7).sin() + 40.0 * (2.0 * w).cos();
        let a_l = (std::f32::consts::TAU * f_l / sr).cos();
        let a_r = (std::f32::consts::TAU * f_r / sr).cos();
        let r_pole = 0.92_f32;
        let y_l = 0.018 * wl + 2.0 * r_pole * a_l * bp_y1_l - r_pole * r_pole * bp_y2_l;
        bp_y2_l = bp_y1_l;
        bp_y1_l = y_l;
        let y_r = 0.018 * wr + 2.0 * r_pole * a_r * bp_y1_r - r_pole * r_pole * bp_y2_r;
        bp_y2_r = bp_y1_r;
        bp_y1_r = y_r;

        let gust = 0.76 + 0.24 * (w - 0.5).sin();
        let l = (lp_l * 1.25 + y_l * 0.10 + wl * 0.01) * gust;
        let r = (lp_r * 1.25 + y_r * 0.10 + wr * 0.01) * gust;
        raw.push(Frame {
            left: (l * 0.70).tanh(),
            right: (r * 0.70).tanh(),
        });
    }
    for i in 0..xfade {
        let a = i as f32 / xfade as f32;
        raw[i].left = raw[i].left * a + raw[n + i].left * (1.0 - a);
        raw[i].right = raw[i].right * a + raw[n + i].right * (1.0 - a);
    }
    raw.truncate(n);
    synth_clip(raw)
}

/// Seamless 3.0 s stereo smooth 2-pole pink rain wash loop (click-free, zero digital pops).
fn synth_rain_storm_loop() -> StaticSoundData {
    let n = (SAMPLE_RATE as f32 * 3.0) as usize;
    let xfade = (SAMPLE_RATE as f32 * 0.25) as usize;
    let total = n + xfade;
    let mut rng_l = XorRng::new(0x5E0_A011);
    let mut rng_r = XorRng::new(0x5E0_A012);
    let mut raw = Vec::with_capacity(total);
    let mut p1_l = 0.0_f32;
    let mut p2_l = 0.0_f32;
    let mut p1_r = 0.0_f32;
    let mut p2_r = 0.0_f32;

    for _ in 0..total {
        let wl = rng_l.next_f32();
        let wr = rng_r.next_f32();
        // Smooth cascaded 2-pole pink-ish filter for natural steady rainfall without click pops.
        p1_l += (wl - p1_l) * 0.16;
        p2_l += (p1_l - p2_l) * 0.06;
        p1_r += (wr - p1_r) * 0.16;
        p2_r += (p1_r - p2_r) * 0.06;
        raw.push(Frame {
            left: ((p1_l * 0.50 + p2_l * 0.85) * 0.72).tanh(),
            right: ((p1_r * 0.50 + p2_r * 0.85) * 0.72).tanh(),
        });
    }
    for i in 0..xfade {
        let a = i as f32 / xfade as f32;
        raw[i].left = raw[i].left * a + raw[n + i].left * (1.0 - a);
        raw[i].right = raw[i].right * a + raw[n + i].right * (1.0 - a);
    }
    raw.truncate(n);
    synth_clip(raw)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn update_weather_audio(
    time: Res<Time>,
    atm: Option<Res<Sector0AtmosphereState>>,
    roofs: Option<Res<Roofs>>,
    ears: listener::Listener,
    joined: Query<&JoinedGame>,
    mut ended: Option<MessageReader<ConnectionEnded>>,
    mut strikes: MessageReader<LightningStrikeEvent>,
    audio_res: Res<KiraAudioState>,
    mut metrics: ResMut<AudioMetrics>,
) {
    let Ok(mut inner) = audio_res.0.lock() else {
        return;
    };
    let disconnected = ended
        .as_mut()
        .is_some_and(|r| r.read().next().is_some())
        || joined.is_empty();
    if disconnected {
        for _ in strikes.read() {}
        inner.weather.stop_loops();
        return;
    }

    let pose = ears.pose();
    let seated = ears.seated();
    let sheltered = pose
        .zip(roofs.as_deref())
        .is_some_and(|((ear, _), roofs)| roofs.is_sheltered_at(ear));

    // 1. Long-range lightning thunder strikes using layered pitched-down real artillery impacts
    // routed onto the shared 6-band LPF buses with true speed-of-sound delay & air absorption.
    let pending: Vec<LightningStrikeEvent> = strikes.read().copied().collect();
    if !pending.is_empty() {
        for ev in pending {
            let (dist, pan) = if let Some((ear, yaw)) = pose {
                let offset = ev.pos - ear;
                (offset.length() as f32, propagation::pan(offset, yaw))
            } else {
                (90.0, 0.0)
            };
            let Some(ac) = thunder_acoustics(dist, sheltered, seated) else {
                continue;
            };
            let world_vol = inner.volumes.world;
            let seq = inner.weather.strike_seq;
            inner.weather.strike_seq = seq.wrapping_add(1);
            let crack_rate = (ac.rate * (0.96 + ((seq % 5) as f32) * 0.02)).clamp(0.48, 0.62);
            let roll_rate = (crack_rate * 0.78).clamp(0.38, 0.50);
            let crack_gain = ac.crack_gain * world_vol;
            let roll_gain = ac.roll_gain * world_vol;

            let crack_data = if crack_gain > 0.015 {
                load_or_cache_clip(&mut inner, THUNDER_CRACK_CLIP, &mut metrics).map(|clip| {
                    clip.start_time(Duration::from_secs_f32(ac.delay_s))
                        .volume(Decibels(linear_gain_to_db(crack_gain)))
                        .panning(Panning((pan * ac.pan_scale).clamp(-0.92, 0.92)))
                        .playback_rate(safe_playback_rate(crack_rate))
                })
            } else {
                None
            };
            let roll_data = if roll_gain > 0.008 {
                load_or_cache_clip(&mut inner, THUNDER_ROLL_CLIP, &mut metrics).map(|clip| {
                    clip.start_time(Duration::from_secs_f32(ac.delay_s + 0.16))
                        .volume(Decibels(linear_gain_to_db(roll_gain)))
                        .panning(Panning((pan * ac.pan_scale * 0.72).clamp(-0.85, 0.85)))
                        .playback_rate(safe_playback_rate(roll_rate))
                })
            } else {
                None
            };

            let inner_ref = &mut *inner;
            if let Some(mgr) = inner_ref.manager.as_mut() {
                for (clip_opt, cutoff) in [
                    (crack_data, ac.crack_cutoff_hz.clamp(220.0, 14_500.0)),
                    (roll_data, ac.roll_cutoff_hz.clamp(160.0, 14_500.0)),
                ] {
                    let Some(clip) = clip_opt else {
                        continue;
                    };
                    let band_idx = ballistics::select_ballistic_band(cutoff);
                    let play_res = if let Some(buses) =
                        inner_ref.spatial_buses.ensure(mgr, inner_ref.room.as_ref())
                    {
                        buses[band_idx].play(clip).map_err(|e| e.to_string())
                    } else {
                        mgr.play(clip).map_err(|e| e.to_string())
                    };
                    if let Err(e) = play_res {
                        metrics.last_error = Some(e);
                    }
                }
            }
            metrics.thunder_sounds_started = metrics.thunder_sounds_started.saturating_add(1);
            metrics.sounds_played_total = metrics.sounds_played_total.saturating_add(1);
            tracing::info!(
                dist_m = dist,
                delay_s = ac.delay_s,
                crack_gain = ac.crack_gain,
                roll_gain = ac.roll_gain,
                roll_cutoff_hz = ac.roll_cutoff_hz,
                sheltered,
                seated,
                "scheduled_lightning_thunder"
            );
        }
    }

    // 2. Continuous blizzard wind howl & liquid rain/storm ambience with shelter/cab muffling.
    let Some(atm) = atm.as_deref() else {
        return;
    };
    let t = time.elapsed_secs();
    let gust_mod = 0.78 + 0.22 * (t * 1.45 + (t * 0.53).sin() * 1.4).sin();
    let wind_raw = (atm.blizzard_haze * (0.28 + 0.36 * atm.thunder_level)
        + atm.thunder_level * (1.0 - atm.snow_cover) * 0.12)
        * gust_mod;
    let shelter_mult = if seated {
        0.38
    } else if sheltered {
        0.46
    } else {
        1.0
    };
    let world_vol = inner.volumes.world;
    let wind_gain = (wind_raw * shelter_mult * world_vol).clamp(0.0, WIND_MAX_GAIN);
    let wind_cutoff = if seated {
        560.0
    } else if sheltered {
        760.0
    } else {
        4_800.0 + f64::from(atm.thunder_level) * 3_200.0
    };
    let wind_rate = 0.88 + 0.24 * atm.thunder_level + 0.08 * gust_mod;

    let liquid = atm.liquid_precipitation();
    let rain_raw = liquid * (0.22 + 0.18 * atm.thunder_level);
    let rain_gain = (rain_raw
        * if seated {
            0.44
        } else if sheltered {
            0.42
        } else {
            1.0
        }
        * world_vol)
        .clamp(0.0, RAIN_MAX_GAIN);
    let rain_cutoff = if seated {
        1_150.0
    } else if sheltered {
        1_050.0
    } else {
        9_200.0 + f64::from(atm.thunder_level) * 3_500.0
    };

    let inner_ref = &mut *inner;
    if wind_gain > 0.015 {
        if inner_ref.weather.wind_loop.is_none() {
            let clip = inner_ref.weather.ensure_clips().blizzard_wind.clone();
            if let Some(mgr) = inner_ref.manager.as_mut() {
                match WeatherLoopChannel::start(mgr, &clip, wind_cutoff) {
                    Ok(ch) => inner_ref.weather.wind_loop = Some(ch),
                    Err(e) => metrics.last_error = Some(e),
                }
            }
        }
        if let Some(ch) = inner_ref.weather.wind_loop.as_mut() {
            ch.apply(wind_gain, wind_cutoff, wind_rate);
        }
    } else {
        inner_ref.weather.wind_loop = None;
    }

    if rain_gain > 0.015 {
        if inner_ref.weather.rain_loop.is_none() {
            let clip = inner_ref.weather.ensure_clips().rain_storm.clone();
            if let Some(mgr) = inner_ref.manager.as_mut() {
                match WeatherLoopChannel::start(mgr, &clip, rain_cutoff) {
                    Ok(ch) => inner_ref.weather.rain_loop = Some(ch),
                    Err(e) => metrics.last_error = Some(e),
                }
            }
        }
        if let Some(ch) = inner_ref.weather.rain_loop.as_mut() {
            ch.apply(rain_gain, rain_cutoff, 0.96 + 0.08 * atm.thunder_level);
        }
    } else {
        inner_ref.weather.rain_loop = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thunder_propagates_past_one_kilometer_with_speed_of_sound_and_air_absorption() {
        let near = thunder_acoustics(15.0, false, false).expect("15m audible");
        let mid = thunder_acoustics(220.0, false, false).expect("220m audible");
        let far = thunder_acoustics(950.0, false, false).expect("950m audible");
        let too_far = thunder_acoustics(1_400.0, false, false);
        assert!(too_far.is_none());

        // Speed-of-sound arrival delay increases linearly (~2.77 s at 950 m).
        assert!((near.delay_s - 15.0 / SPEED_OF_SOUND_MPS).abs() < 0.002);
        assert!((far.delay_s - 950.0 / SPEED_OF_SOUND_MPS).abs() < 0.005);

        // Close strike has strong razor crack; far strike is pure rolling low-passed rumble.
        assert!(near.crack_gain > 0.65 && mid.crack_gain < near.crack_gain * 0.15);
        assert_eq!(far.crack_gain, 0.0);
        assert!(far.roll_gain > 0.04, "distant 950m thunder must stay audible: {}", far.roll_gain);
        assert!(near.roll_cutoff_hz > mid.roll_cutoff_hz && mid.roll_cutoff_hz > far.roll_cutoff_hz);

        // Vehicle cab & indoor shelter muffle highs while preserving deep sub-bass rumble.
        let cab = thunder_acoustics(30.0, false, true).expect("cab audible");
        let open = thunder_acoustics(30.0, false, false).expect("open audible");
        assert!(cab.crack_cutoff_hz < open.crack_cutoff_hz * 0.4);
        assert!(cab.roll_gain > open.roll_gain * 0.65);
        assert!((0.38..=0.62).contains(&near.rate));
        assert!((0.38..=0.62).contains(&far.rate));
        assert!(thunder_acoustics(f32::NAN, false, false).is_none());

        // Real thunder clips exist on disk and decode cleanly with Kira.
        let sounds_root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("client")
            .join("src")
            .join("main")
            .join("resources")
            .join("assets")
            .join("sector0")
            .join("sounds");
        for rel in [THUNDER_CRACK_CLIP, THUNDER_ROLL_CLIP] {
            let clip = StaticSoundData::from_file(sounds_root.join(rel))
                .unwrap_or_else(|e| panic!("decode {rel}: {e}"));
            assert!(clip.duration().as_secs_f64() > 0.2, "{rel}");
        }
    }

    #[test]
    fn synthesized_weather_clips_are_softened_click_free_and_bounded() {
        assert_eq!(WIND_MAX_GAIN, 0.25);
        assert_eq!(RAIN_MAX_GAIN, 0.22);

        let wind = synth_blizzard_wind_loop();
        let rain = synth_rain_storm_loop();
        for (name, clip, peak_lo, peak_hi) in [
            ("blizzard_wind", &wind, 0.08_f32, 0.72_f32),
            ("rain_storm", &rain, 0.08_f32, 0.65_f32),
        ] {
            assert!(!clip.frames.is_empty(), "{name} empty");
            let mut peak = 0.0_f32;
            for f in clip.frames.iter() {
                assert!(f.left.is_finite() && f.right.is_finite(), "{name} non-finite");
                peak = peak.max(f.left.abs()).max(f.right.abs());
            }
            assert!(
                (peak_lo..=peak_hi).contains(&peak),
                "{name} unexpected softened peak={peak} (expected {peak_lo}..={peak_hi})"
            );
        }

        // Smooth 2-pole pink rain wash must have zero digital click pops.
        let max_rain_step = rain
            .frames
            .windows(2)
            .map(|w| (w[1].left - w[0].left).abs().max((w[1].right - w[0].right).abs()))
            .fold(0.0_f32, f32::max);
        assert!(
            max_rain_step < 0.16,
            "rain wash contains sharp click spike: max_step={max_rain_step}"
        );
    }
}
