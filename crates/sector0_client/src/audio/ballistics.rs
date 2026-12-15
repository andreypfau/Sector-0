//! Distance-delayed, air-absorbed, wall-occluded ballistic audio for small arms,
//! heavy cannons, impacts, ricochets, and supersonic/subsonic bullet flybys.
use std::sync::Arc;
use std::time::Duration;

use bevy::prelude::*;
use glam::DVec3;
use kira::effect::filter::FilterBuilder;
use kira::sound::static_sound::StaticSoundData;
use kira::track::{TrackBuilder, TrackHandle};
use kira::{Decibels, Frame, Panning};
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_client_world::column_store::ColumnStore;

use crate::tactical::physics::{BulletFlybyEvent, SPEED_OF_SOUND_MPS};

use super::{
    AudioMetrics, KiraAudioState, linear_gain_to_db, listener, load_or_cache_clip, propagation,
    safe_playback_rate,
};

const SAMPLE_RATE: u32 = 44_100;
const MAX_ACOUSTIC_DELAY_S: f32 = 4.5;
/// Six persistent LPF band buses shared by all ballistic shots/explosions so rapid fire
/// and Grad salvos never exhaust Kira's 128 sub-track limit.
const BALLISTIC_BAND_HZ: [f64; 6] = [18_000.0, 8_500.0, 4_200.0, 2_100.0, 1_050.0, 480.0];

#[inline]
pub(crate) fn select_ballistic_band(cutoff_hz: f64) -> usize {
    if cutoff_hz >= 12_000.0 {
        0
    } else if cutoff_hz >= 6_000.0 {
        1
    } else if cutoff_hz >= 3_000.0 {
        2
    } else if cutoff_hz >= 1_500.0 {
        3
    } else if cutoff_hz >= 720.0 {
        4
    } else {
        5
    }
}

/// Spatial ballistic one-shot (gunshot, cannon blast, impact, ricochet).
#[derive(Message, Clone, Copy, Debug)]
pub struct BallisticSound {
    pub clip: &'static str,
    pub pos: DVec3,
    pub max_range_m: f32,
    pub base_gain: f32,
    pub rate: f32,
    pub enclosure_01: f32,
    pub is_local: bool,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct BallisticAcoustics {
    pub audible: bool,
    pub delay_s: f32,
    pub gain: f32,
    pub pan: f32,
    pub cutoff_hz: f64,
    pub indoor_slap_gain: f32,
}

#[must_use]
pub(crate) fn infantry_shot_range_m(weapon_kind: u8, suppressed: bool) -> f32 {
    if suppressed {
        return match weapon_kind {
            2 => 145.0, // AWM .338 suppressed
            3 => 125.0, // SVDS suppressed
            6 => 115.0, // Shotgun 12g suppressed
            _ => 95.0,
        };
    }
    match weapon_kind {
        2 => 820.0, // AWM .338
        3 => 680.0, // SVDS 7.62x54R
        4 => 220.0, // Glock-17 9x19
        5 => 320.0, // Deagle .50 AE
        6 => 560.0, // Shotgun 12g
        _ => 520.0, // AK-12 / M4A1
    }
}

#[must_use]
#[allow(dead_code)]
pub(crate) fn projectile_shot_range_m(caliber_mm: f32) -> f32 {
    if caliber_mm >= 145.0 {
        1_450.0
    } else if caliber_mm >= 40.0 {
        1_250.0
    } else {
        620.0
    }
}

#[must_use]
pub(crate) fn compute_ballistic_acoustics(
    offset: DVec3,
    yaw_deg: f32,
    max_range_m: f32,
    base_gain: f32,
    wall_cover: f32,
    enclosure_01: f32,
    seated: bool,
    is_local: bool,
) -> BallisticAcoustics {
    let enc = enclosure_01.clamp(0.0, 1.0);
    if is_local {
        let local_cap = if base_gain > 1.05 { 0.795 } else { 0.78 };
        return BallisticAcoustics {
            audible: base_gain > 0.001,
            delay_s: 0.0,
            // Stay below output::Output 0.80 limiter knee so rapid fire never pumps or clips.
            gain: (base_gain * 0.72 * (1.0 + enc * 0.08)).clamp(0.0, local_cap),
            pan: 0.0,
            cutoff_hz: 18_500.0,
            indoor_slap_gain: if enc > 0.25 { (enc - 0.25) * 0.42 } else { 0.0 },
        };
    }
    let dist = offset.length() as f32;
    if !dist.is_finite() || !max_range_m.is_finite() || max_range_m <= 1.0 || dist >= max_range_m {
        return BallisticAcoustics {
            audible: false,
            delay_s: 0.0,
            gain: 0.0,
            pan: 0.0,
            cutoff_hz: 400.0,
            indoor_slap_gain: 0.0,
        };
    }

    let delay_s = if dist < 6.0 {
        0.0
    } else {
        (dist / SPEED_OF_SOUND_MPS).clamp(0.0, MAX_ACOUSTIC_DELAY_S)
    };
    let ref_dist = (max_range_m * 0.065).clamp(8.0, 65.0);
    let inv_dist = 1.0 / (1.0 + (dist / ref_dist).powf(1.18));
    let tail = (1.0 - (dist / max_range_m).powi(2)).clamp(0.0, 1.0);
    let cover = wall_cover.clamp(0.0, 4.0);
    let wall_gain = 1.0 - (cover * 0.15).min(0.68);
    let cab_gain = if seated { 0.48 } else { 1.0 };
    let max_gain = if base_gain > 1.05 { 1.0 } else { 0.76 };
    let gain = (base_gain * 0.76 * inv_dist * tail * wall_gain * cab_gain).clamp(0.0, max_gain);

    let air_cutoff = 17_500.0 / (1.0 + (dist / 72.0).powf(1.35));
    let wall_cutoff = 0.30_f32.powf((cover / 2.1).clamp(0.0, 2.0));
    let cab_cutoff = if seated { 0.34 } else { 1.0 };
    let cutoff_hz = f64::from((air_cutoff * wall_cutoff * cab_cutoff).clamp(240.0, 17_500.0));

    // Distant horizon shots soften stereo pan slightly so they sit naturally in the soundscape.
    let pan_scale = (1.0 - (dist / (max_range_m * 1.4)).clamp(0.0, 0.35)).clamp(0.65, 1.0);
    let pan = propagation::pan(offset, yaw_deg) * pan_scale;
    let indoor_slap_gain = if enc > 0.35 && dist < 45.0 {
        (enc - 0.35) * 0.32 * (1.0 - dist / 45.0)
    } else {
        0.0
    };

    BallisticAcoustics {
        audible: gain > 0.008,
        delay_s,
        gain,
        pan,
        cutoff_hz,
        indoor_slap_gain,
    }
}

struct BallisticBanks {
    supersonic_whip: StaticSoundData,
    subsonic_whiz: StaticSoundData,
    indoor_slap: StaticSoundData,
}

#[derive(Default)]
pub(crate) struct BallisticAudio {
    banks: Option<BallisticBanks>,
    buses: Option<[TrackHandle; 6]>,
    buses_with_room: bool,
}

impl BallisticAudio {
    fn banks(&mut self) -> &BallisticBanks {
        self.banks.get_or_insert_with(|| BallisticBanks {
            supersonic_whip: synth_supersonic_whip(),
            subsonic_whiz: synth_subsonic_whiz(),
            indoor_slap: synth_indoor_slap(),
        })
    }

    fn ensure_buses<B: kira::backend::Backend>(
        &mut self,
        mgr: &mut kira::AudioManager<B>,
        room: Option<&super::environment::Bus>,
    ) -> Option<&mut [TrackHandle; 6]> {
        let want_room = room.is_some();
        if self.buses.is_none() || self.buses_with_room != want_room {
            let mut built = Vec::with_capacity(6);
            for (idx, &hz) in BALLISTIC_BAND_HZ.iter().enumerate() {
                let mut builder = TrackBuilder::new().sound_capacity(64);
                if idx > 0 {
                    builder = builder.with_effect(FilterBuilder::new().cutoff(hz));
                }
                if let Some(bus) = room {
                    builder = bus.route(builder, false);
                }
                match mgr.add_sub_track(builder) {
                    Ok(handle) => built.push(handle),
                    Err(_) => return None,
                }
            }
            if let Ok(arr) = built.try_into() {
                self.buses = Some(arr);
                self.buses_with_room = want_room;
            }
        }
        self.buses.as_mut()
    }
}

#[inline]
fn next_noise(state: &mut u32) -> f32 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *state = x;
    ((x >> 9) as f32 / ((1u32 << 23) as f32)) * 2.0 - 1.0
}

/// Sharp N-wave shock-cone crack + short air-tear tail (~0.19 s) for supersonic rifle/cannon rounds.
fn synth_supersonic_whip() -> StaticSoundData {
    let len = (SAMPLE_RATE as f32 * 0.19) as usize;
    let mut frames = Vec::with_capacity(len);
    let mut rng = 0x51A9_23B7u32;
    let mut lp = 0.0_f32;
    let mut prev = 0.0_f32;
    for i in 0..len {
        let t = i as f32 / SAMPLE_RATE as f32;
        let w = next_noise(&mut rng);
        lp += 0.24 * (w - lp);
        let hp = w - prev;
        prev = w;
        // Double-peak N-wave snap in the first 7 ms.
        let n_wave = if t < 0.0045 {
            (1.0 - t / 0.0045) * 1.15
        } else if t < 0.009 {
            -((t - 0.0045) / 0.0045) * 0.82
        } else {
            0.0
        };
        let crack = (hp * 0.58 + w * 0.42) * (-t * 48.0).exp();
        let air_tail = lp * (-t * 16.0).exp() * 0.42;
        let onset = (t / 0.002).min(1.0);
        let fade = ((len - i) as f32 / (SAMPLE_RATE as f32 * 0.025)).min(1.0);
        let s = ((n_wave + crack * 0.85 + air_tail) * 0.72 * onset * fade).clamp(-0.98, 0.98);
        frames.push(Frame::from_mono(s));
    }
    StaticSoundData {
        sample_rate: SAMPLE_RATE,
        frames: Arc::from(frames),
        settings: Default::default(),
        slice: None,
    }
}

/// Soft Doppler air-whoosh (~0.22 s) with no sonic boom — used for subsonic rounds (e.g. 5.45 US).
fn synth_subsonic_whiz() -> StaticSoundData {
    let len = (SAMPLE_RATE as f32 * 0.22) as usize;
    let mut frames = Vec::with_capacity(len);
    let mut rng = 0x9C41_7F2Du32;
    let mut bp_y1 = 0.0_f32;
    let mut bp_y2 = 0.0_f32;
    let mut phase = 0.0_f32;
    for i in 0..len {
        let t = i as f32 / SAMPLE_RATE as f32;
        let u = (t / 0.22).clamp(0.0, 1.0);
        // Smooth Doppler pitch drop as the subsonic projectile passes the ear.
        let freq = 1050.0 * (1.0 - 0.58 * u);
        phase += std::f32::consts::TAU * freq / SAMPLE_RATE as f32;
        let w = next_noise(&mut rng);
        bp_y1 += 0.14 * (w - bp_y1);
        bp_y2 += 0.04 * (bp_y1 - bp_y2);
        let air = (bp_y1 - bp_y2) * 2.2;
        let env = (u / 0.28).min(1.0) * (1.0 - u).powf(1.35);
        let s = ((air * 0.78 + phase.sin() * 0.16) * env * 0.55).clamp(-0.92, 0.92);
        frames.push(Frame::from_mono(s));
    }
    StaticSoundData {
        sample_rate: SAMPLE_RATE,
        frames: Arc::from(frames),
        settings: Default::default(),
        slice: None,
    }
}

/// Short tight indoor reflection tail (~0.24 s) layered when firing inside enclosed rooms (`enclosure_q`).
fn synth_indoor_slap() -> StaticSoundData {
    let len = (SAMPLE_RATE as f32 * 0.24) as usize;
    let mut frames = Vec::with_capacity(len);
    let mut rng = 0x3E71_A549u32;
    let mut lp_l = 0.0_f32;
    let mut lp_r = 0.0_f32;
    for i in 0..len {
        let t = i as f32 / SAMPLE_RATE as f32;
        let wl = next_noise(&mut rng);
        let wr = next_noise(&mut rng);
        lp_l += 0.12 * (wl - lp_l);
        lp_r += 0.11 * (wr - lp_r);
        let tap1 = (-(t - 0.018).abs() * 140.0).exp();
        let tap2 = (-(t - 0.044).abs() * 85.0).exp() * 0.65;
        let tail = (-t * 11.5).exp() * 0.45;
        let env = (tap1 + tap2 + tail) * (t / 0.008).min(1.0);
        let fade = ((len - i) as f32 / (SAMPLE_RATE as f32 * 0.04)).min(1.0);
        frames.push(Frame::new(
            (lp_l * env * 0.68 * fade).clamp(-0.95, 0.95),
            (lp_r * env * 0.68 * fade).clamp(-0.95, 0.95),
        ));
    }
    StaticSoundData {
        sample_rate: SAMPLE_RATE,
        frames: Arc::from(frames),
        settings: Default::default(),
        slice: None,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn play_ballistic_audio(
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    ears: listener::Listener,
    phys: Option<Res<crate::tactical::physics::SecondaryPhysicsState>>,
    mut ballistic: MessageReader<BallisticSound>,
    mut flybys: Option<MessageReader<BulletFlybyEvent>>,
    audio_res: Res<KiraAudioState>,
    mut metrics: ResMut<AudioMetrics>,
) {
    let Ok(mut audio) = audio_res.0.lock() else {
        return;
    };
    let pose = ears.pose();
    let seated = ears.seated();
    let conc = phys.as_deref().map_or(0.0, |p| {
        if p.concussion_trauma.is_finite() {
            p.concussion_trauma.clamp(0.0, 1.0)
        } else {
            0.0
        }
    });
    let conc_duck = 1.0 - 0.68 * conc;
    let conc_cutoff = 18_500.0 * f64::from((1.0 - 0.94 * conc).max(0.045));
    let terrain = propagation::Terrain(columns.as_deref().zip(blocks.as_deref()));

    for ev in ballistic.read() {
        let (offset, yaw, cover) = if let Some((ear, yaw)) = pose {
            let off = ev.pos - ear;
            let dist = off.length();
            let cov = if !ev.is_local && dist.is_finite() && dist <= 150.0 {
                terrain.cover(ear, ev.pos)
            } else {
                0.0
            };
            (off, yaw, cov)
        } else {
            (DVec3::ZERO, 0.0, 0.0)
        };
        let mut ac = compute_ballistic_acoustics(
            offset,
            yaw,
            ev.max_range_m,
            ev.base_gain,
            cover,
            ev.enclosure_01,
            seated,
            ev.is_local,
        );
        if conc > 0.02 {
            ac.gain *= conc_duck;
            ac.cutoff_hz = ac.cutoff_hz.min(conc_cutoff);
        }
        let weapons_vol = audio.volumes.weapons;
        ac.gain *= weapons_vol;
        ac.indoor_slap_gain *= weapons_vol;
        if !ac.audible || ac.gain <= 0.001 {
            continue;
        }
        let Some(raw_clip) = load_or_cache_clip(&mut audio, ev.clip, &mut metrics) else {
            continue;
        };
        let mut clip = raw_clip
            .volume(Decibels(linear_gain_to_db(ac.gain)))
            .panning(Panning(ac.pan))
            .playback_rate(safe_playback_rate(ev.rate));
        if ac.delay_s > 0.002 {
            clip = clip.start_time(Duration::from_secs_f32(ac.delay_s));
        }

        // Avoid double-reverb when the real spatial room bus is active, and avoid leaking
        // synthetic room slap into dry comparison recordings (`SECTOR0_ROOM_AUDIO=0`).
        let room_disabled =
            std::env::var_os("SECTOR0_ROOM_AUDIO").as_deref() == Some(std::ffi::OsStr::new("0"));
        let slap_clip = (ac.indoor_slap_gain > 0.02 && audio.room.is_none() && !room_disabled)
            .then(|| {
                let mut s = audio
                    .ballistics
                    .banks()
                    .indoor_slap
                    .clone()
                    .volume(Decibels(linear_gain_to_db(ac.indoor_slap_gain * 0.65)))
                    .panning(Panning(ac.pan * 0.5));
                if ac.delay_s > 0.002 {
                    s = s.start_time(Duration::from_secs_f32(ac.delay_s));
                }
                s
            });

        let band_idx = if ev.is_local && ac.cutoff_hz >= 17_000.0 {
            0
        } else {
            select_ballistic_band(ac.cutoff_hz)
        };
        let audio = &mut *audio;
        if let Some(mgr) = audio.manager.as_mut() {
            let play_res = if let Some(buses) =
                audio.ballistics.ensure_buses(mgr, audio.room.as_ref())
            {
                let tr = &mut buses[band_idx];
                tr.play(clip).map_err(|e| e.to_string()).map(|_| {
                    if let Some(slap) = slap_clip {
                        let _ = tr.play(slap);
                    }
                })
            } else {
                mgr.play(clip).map_err(|e| e.to_string()).map(|_| {
                    if let Some(slap) = slap_clip {
                        let _ = mgr.play(slap);
                    }
                })
            };
            if let Err(err) = play_res {
                tracing::warn!(%err, clip = ev.clip, band_idx, "failed to play ballistic audio via kira");
                metrics.last_error = Some(err);
            } else {
                metrics.sounds_played_total = metrics.sounds_played_total.saturating_add(1);
            }
        } else {
            metrics.sounds_played_total = metrics.sounds_played_total.saturating_add(1);
        }
    }

    // Supersonic crack & subsonic air-whiz cues emitted by the client bullet tracker.
    // Prefer the recorded Tarkov/Sector-0 near/mid crack & subsonic whiz clips on disk,
    // falling back to procedural synth only if an asset file is unavailable.
    if let Some(ref mut flyby_reader) = flybys {
        const NEAR_CRACKS: [&str; 4] = [
            "weapon/bullet_crack_near_1.ogg",
            "weapon/bullet_crack_near_2.ogg",
            "weapon/bullet_crack_near_3.ogg",
            "weapon/bullet_crack_near_4.ogg",
        ];
        const MID_CRACKS: [&str; 4] = [
            "weapon/bullet_crack_mid_1.ogg",
            "weapon/bullet_crack_mid_2.ogg",
            "weapon/bullet_crack_mid_3.ogg",
            "weapon/bullet_crack_mid_4.ogg",
        ];
        const SUBSONIC_WHIZ: [&str; 3] = [
            "weapon/bullet_whiz_subsonic_1.ogg",
            "weapon/bullet_whiz_subsonic_2.ogg",
            "weapon/bullet_whiz_subsonic_3.ogg",
        ];
        for fb in flyby_reader.read() {
            let Some((ear, yaw)) = pose else {
                continue;
            };
            let off = fb.pos - ear;
            let pan = propagation::pan(off, yaw);
            let h = (fb.pos.x.to_bits()
                ^ fb.pos.z.to_bits().rotate_left(13)
                ^ metrics.sounds_played_total as u64) as usize;
            let (clip_path, gain, rate) = if fb.supersonic && fb.caliber_mm >= 40.0 {
                // Java SupersonicCrackSolver parity for tank/artillery shells (`>= 40mm`).
                let cal_norm = (fb.caliber_mm / 120.0).min(1.25);
                let dist_factor = (1.0 - (fb.closest_dist_m / 10.0).clamp(0.0, 1.0)).powf(0.65);
                let base_vol = ((0.65 + 0.35 * cal_norm) * (0.45 + 0.55 * dist_factor))
                    .clamp(0.25, 1.35)
                    * if seated { 0.30 } else { 1.0 };
                let g = (base_vol * audio.volumes.weapons).clamp(0.0, 1.0);
                let p = (1.04 - 0.18 * (fb.caliber_mm / 120.0).min(1.2)).clamp(0.78, 1.12);
                ("ballistics/supersonic_crack.ogg", g, p)
            } else {
                let max_r = if fb.supersonic { 9.5 } else { 4.8 };
                let prox = (1.0 - (fb.closest_dist_m / max_r).clamp(0.0, 1.0)).powf(0.95);
                let cab_mult = if seated { 0.32 } else { 1.0 };
                let g = (if fb.supersonic { 1.15 } else { 0.82 }
                    * (0.28 + 0.72 * prox)
                    * cab_mult
                    * audio.volumes.weapons)
                    .clamp(0.0, 1.35);
                let jitter = 0.94 + ((h & 0x1f) as f32 / 31.0) * 0.14;
                let p = if fb.caliber_mm >= 8.0 {
                    0.92 * jitter
                } else {
                    1.02 * jitter
                };
                let path = if fb.supersonic {
                    if fb.closest_dist_m <= 3.8 {
                        NEAR_CRACKS[h % NEAR_CRACKS.len()]
                    } else {
                        MID_CRACKS[h % MID_CRACKS.len()]
                    }
                } else {
                    SUBSONIC_WHIZ[h % SUBSONIC_WHIZ.len()]
                };
                (path, g, p)
            };
            if gain < 0.02 {
                continue;
            }
            let base = load_or_cache_clip(&mut audio, clip_path, &mut metrics).unwrap_or_else(|| {
                if fb.supersonic {
                    audio.ballistics.banks().supersonic_whip.clone()
                } else {
                    audio.ballistics.banks().subsonic_whiz.clone()
                }
            });
            let clip = base
                .volume(Decibels(linear_gain_to_db(gain)))
                .panning(Panning(pan))
                .playback_rate(safe_playback_rate(rate));
            if let Some(mgr) = audio.manager.as_mut() {
                if let Err(err) = mgr.play(clip) {
                    metrics.last_error = Some(err.to_string());
                } else {
                    metrics.sounds_played_total = metrics.sounds_played_total.saturating_add(1);
                }
            } else {
                metrics.sounds_played_total = metrics.sounds_played_total.saturating_add(1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ballistic_acoustics_applies_speed_of_sound_air_lowpass_and_occlusion() {
        let near = compute_ballistic_acoustics(
            DVec3::new(12.0, 0.0, 0.0),
            0.0,
            520.0,
            1.0,
            0.0,
            0.0,
            false,
            false,
        );
        let far = compute_ballistic_acoustics(
            DVec3::new(343.0, 0.0, 0.0),
            0.0,
            520.0,
            1.0,
            0.0,
            0.0,
            false,
            false,
        );
        let walled = compute_ballistic_acoustics(
            DVec3::new(12.0, 0.0, 0.0),
            0.0,
            520.0,
            1.0,
            2.5,
            0.0,
            false,
            false,
        );
        let out_of_range = compute_ballistic_acoustics(
            DVec3::new(150.0, 0.0, 0.0),
            0.0,
            infantry_shot_range_m(0, true),
            1.0,
            0.0,
            0.0,
            false,
            false,
        );
        assert!(near.audible && far.audible);
        assert!((far.delay_s - 1.0).abs() < 0.01);
        assert!(far.cutoff_hz < near.cutoff_hz * 0.25);
        assert!(walled.cutoff_hz < near.cutoff_hz * 0.4);
        assert!(walled.gain < near.gain);
        assert!(!out_of_range.audible);
    }

    #[test]
    fn local_indoor_shot_triggers_slap_and_zero_delay() {
        let indoor = compute_ballistic_acoustics(
            DVec3::ZERO,
            0.0,
            520.0,
            1.0,
            0.0,
            0.85,
            false,
            true,
        );
        let outdoor = compute_ballistic_acoustics(
            DVec3::ZERO,
            0.0,
            520.0,
            1.0,
            0.0,
            0.0,
            false,
            true,
        );
        assert_eq!(indoor.delay_s, 0.0);
        assert!(indoor.indoor_slap_gain > 0.2);
        assert_eq!(outdoor.indoor_slap_gain, 0.0);
    }

    #[test]
    fn procedural_flyby_and_slap_buffers_are_bounded_and_non_empty() {
        for (name, data) in [
            ("whip", synth_supersonic_whip()),
            ("whiz", synth_subsonic_whiz()),
            ("slap", synth_indoor_slap()),
        ] {
            assert!(!data.frames.is_empty(), "{name}");
            let peak = data
                .frames
                .iter()
                .map(|f| f.left.abs().max(f.right.abs()))
                .fold(0.0_f32, f32::max);
            assert!(peak > 0.15 && peak <= 1.0, "{name} peak={peak}");
            let first = data.frames[0].left.abs().max(data.frames[0].right.abs());
            assert!(first < 0.05, "{name} onset click first={first}");
        }
        assert_eq!(select_ballistic_band(18_000.0), 0);
        assert_eq!(select_ballistic_band(4_200.0), 2);
        assert_eq!(select_ballistic_band(400.0), 5);
        let hot = compute_ballistic_acoustics(DVec3::ZERO, 0.0, 520.0, 1.5, 0.0, 1.0, false, true);
        assert!(hot.gain <= 0.80, "ballistic gain must stay under 0.80 limiter knee: {}", hot.gain);
    }
}
