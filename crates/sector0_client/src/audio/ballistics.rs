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
/// Sentinel clip key routed to the cached procedural rolling-thunder explosion tail.
pub(crate) const SYNTH_EXPLOSION_TAIL_CLIP: &str = "__synth/explosion_tail";
/// Six persistent LPF band buses shared by all ballistic shots/explosions/casings so rapid fire
/// and Grad salvos never exhaust Kira's 128 sub-track limit.
const BALLISTIC_BAND_HZ: [f64; 6] = [18_000.0, 8_500.0, 4_200.0, 2_100.0, 1_050.0, 480.0];

/// Floor surface category used to route shell casing bounces onto the shared 6-band LPF buses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CasingSurface {
    Metal,
    Stone,
    Wood,
    DirtSoft,
}

/// Maps floor surface + hull material (`Shotgun12g` plastic hull) to one of the 6 LPF bus indices.
#[inline]
#[must_use]
pub(crate) const fn casing_surface_band(surface: CasingSurface, is_plastic_hull: bool) -> usize {
    let base = match surface {
        CasingSurface::Metal => 0,    // 18_000 Hz
        CasingSurface::Stone => 1,    // 8_500 Hz
        CasingSurface::Wood => 2,     // 4_200 Hz
        CasingSurface::DirtSoft => 4, // 1_050 Hz
    };
    if is_plastic_hull && base < 3 {
        3 // 2_100 Hz plastic hull resonance
    } else {
        base
    }
}

/// Shell casing ground-bounce routed directly onto the 6 persistent LPF buses (zero per-bounce sub-tracks).
#[derive(Message, Clone, Copy, Debug)]
pub struct CasingBounceSound {
    pub clip: &'static str,
    pub pos: DVec3,
    pub gain: f32,
    pub rate: f32,
    pub surface_band: u8,
}

/// Builds the 3 acoustic explosion layers (Near Crack `0..65 m`, Mid Boom `0..450 m`,
/// Far Tail `25..1500 m` OGG + procedural rumble) using verified on-disk `.ogg` clips.
#[must_use]
pub(crate) fn build_explosion_layers(
    origin: DVec3,
    dist_m: f32,
    source_kind: u8,
    tnt_eq_kg: f32,
    variant_seed: u32,
) -> Vec<BallisticSound> {
    // Only actual detonations (Explosion=0, Shahed=4, Grenade=5); muzzle/backblast/RATO have own cues.
    if !origin.is_finite()
        || !dist_m.is_finite()
        || !tnt_eq_kg.is_finite()
        || tnt_eq_kg <= 0.0
        || !matches!(source_kind, 0 | 4 | 5)
    {
        return Vec::new();
    }
    let j0 = ((variant_seed & 31) as f32) / 31.0;
    let j1 = (((variant_seed >> 5) & 31) as f32) / 31.0;
    let alt = (variant_seed & 1) == 1;
    let tnt_norm = (tnt_eq_kg / 8.0).clamp(0.0, 1.0);
    let mut layers = Vec::with_capacity(4);

    // Layer 1: Near Crack (0..65 m) — crisp high-band shock transient.
    if dist_m <= 65.0 {
        let clip = if source_kind == 5 || tnt_eq_kg < 0.35 {
            "grenade/frag_blast.ogg"
        } else if source_kind == 4 {
            "abrams/impact_pen.ogg"
        } else if tnt_eq_kg < 1.6 {
            "abrams/era_detonate.ogg"
        } else if tnt_eq_kg < 3.5 {
            "abrams/cookoff_pop.ogg"
        } else {
            "abrams/impact_pen.ogg"
        };
        layers.push(BallisticSound {
            clip,
            pos: origin,
            max_range_m: 68.0,
            base_gain: (0.90 + 0.22 * tnt_norm).clamp(0.85, 1.15),
            rate: 0.94 + j0 * 0.12,
            enclosure_01: 0.0,
            is_local: false,
        });
    }

    // Layer 2: Mid Boom (0..450 m) — chest-thump body scaled by ordnance yield.
    if dist_m <= 450.0 {
        let (clip, base_gain) = if source_kind == 4 {
            ("uav/shahed_explosion.ogg", 1.32)
        } else if tnt_eq_kg >= 4.0 {
            (
                if alt {
                    "artillery/impact_heavy_2.ogg"
                } else {
                    "artillery/impact_heavy.ogg"
                },
                1.35,
            )
        } else {
            let clip = if alt {
                "mlrs/impact_grad_2.ogg"
            } else {
                "mlrs/impact_grad.ogg"
            };
            let gain = if source_kind == 5 { 0.62 } else { 1.08 };
            (clip, gain)
        };
        layers.push(BallisticSound {
            clip,
            pos: origin,
            max_range_m: 450.0,
            base_gain,
            rate: 0.94 + j1 * 0.10,
            enclosure_01: 0.0,
            is_local: false,
        });
    }

    // Layer 3: Far Tail (25..1500 m) — pitched-down low-passed impact + procedural rolling rumble.
    if (25.0..=1_500.0).contains(&dist_m) && tnt_eq_kg >= 0.05 {
        layers.push(BallisticSound {
            clip: "artillery/impact_heavy.ogg",
            pos: origin,
            max_range_m: 1_500.0,
            base_gain: (0.52 + 0.48 * tnt_norm).clamp(0.45, 1.10),
            rate: 0.62 + j0 * 0.14,
            enclosure_01: 0.0,
            is_local: false,
        });
        layers.push(BallisticSound {
            clip: SYNTH_EXPLOSION_TAIL_CLIP,
            pos: origin,
            max_range_m: 1_500.0,
            base_gain: (0.45 + 0.45 * tnt_norm).clamp(0.40, 0.95),
            rate: 0.88 + j1 * 0.22,
            enclosure_01: 0.0,
            is_local: false,
        });
    }

    layers
}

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
    explosion_tail: StaticSoundData,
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
            explosion_tail: synth_explosion_tail(),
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

/// Procedural distant rolling-thunder explosion tail (~2.2 s, low-passed ~180..420 Hz)
/// layered onto far explosions so distant artillery/HE carries across valleys naturally.
pub(crate) fn synth_explosion_tail() -> StaticSoundData {
    let len = (SAMPLE_RATE as f32 * 2.2) as usize;
    let mut frames = Vec::with_capacity(len);
    let mut rng_l = 0x6A3F_91D3u32;
    let mut rng_r = 0xB419_57A1u32;
    let mut b1_l = 0.0_f32;
    let mut b2_l = 0.0_f32;
    let mut b1_r = 0.0_f32;
    let mut b2_r = 0.0_f32;
    let mut sub_phase = 0.0_f32;
    let sr = SAMPLE_RATE as f32;
    // Multi-lobe terrain/valley echo bumps over 2.2 s.
    let lobes: [(f32, f32, f32); 4] = [
        (0.08, 0.22, 1.00),
        (0.42, 0.28, 0.72),
        (0.95, 0.36, 0.48),
        (1.48, 0.42, 0.28),
    ];

    for i in 0..len {
        let t = i as f32 / sr;
        let wl = next_noise(&mut rng_l);
        let wr = next_noise(&mut rng_r);
        // Two cascaded 1-pole LPFs (~390 Hz -> ~210 Hz) shape pink/brown rolling rumble.
        b1_l += (wl - b1_l) * 0.055;
        b2_l += (b1_l - b2_l) * 0.030;
        b1_r += (wr - b1_r) * 0.055;
        b2_r += (b1_r - b2_r) * 0.030;

        let sub_freq = 26.0 + 30.0 * (-t * 2.4).exp();
        sub_phase += std::f32::consts::TAU * sub_freq / sr;
        let sub = sub_phase.sin() * (-t * 1.45).exp() * 0.36;

        let mut env = (-t * 1.15).exp() * 0.55;
        for &(center, width, amp) in &lobes {
            let d = (t - center) / width;
            env += amp * (-0.5 * d * d).exp() * 0.52;
        }
        let onset = (t / 0.018).min(1.0);
        let fade = ((len - i) as f32 / (sr * 0.38)).min(1.0).powi(2);
        let gain = onset * fade;
        let l = ((b2_l * 3.8 + b1_l * 0.65) * env + sub) * gain;
        let r = ((b2_r * 3.8 + b1_r * 0.65) * env + sub) * gain;
        frames.push(Frame::new(
            (l * 0.90).tanh().clamp(-0.95, 0.95),
            (r * 0.90).tanh().clamp(-0.95, 0.95),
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
    _phys: Option<Res<crate::tactical::physics::SecondaryPhysicsState>>,
    mut ballistic: MessageReader<BallisticSound>,
    mut casings: Option<MessageReader<CasingBounceSound>>,
    mut flybys: Option<MessageReader<BulletFlybyEvent>>,
    audio_res: Res<KiraAudioState>,
    mut metrics: ResMut<AudioMetrics>,
) {
    let Ok(mut audio) = audio_res.0.lock() else {
        return;
    };
    let pose = ears.pose();
    let seated = ears.seated();
    // Real-time cotton-ears LPF + ear-ducking runs on `audio::output::Output` across the full mix;
    // avoid double-ducking individual ballistic shots here.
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
        // Far-tail explosion layers always sit inside the low-pass rumble bands (480..1050 Hz).
        if ev.clip == SYNTH_EXPLOSION_TAIL_CLIP {
            ac.cutoff_hz = ac.cutoff_hz.min(480.0);
        } else if ev.clip == "artillery/impact_heavy.ogg" && ev.rate <= 0.78 {
            ac.cutoff_hz = ac.cutoff_hz.min(1_050.0);
        }
        let weapons_vol = audio.volumes.weapons;
        ac.gain *= weapons_vol;
        ac.indoor_slap_gain *= weapons_vol;
        if !ac.audible || ac.gain <= 0.001 {
            continue;
        }
        let raw_clip = if ev.clip == SYNTH_EXPLOSION_TAIL_CLIP {
            audio.ballistics.banks().explosion_tail.clone()
        } else {
            let Some(loaded) = load_or_cache_clip(&mut audio, ev.clip, &mut metrics) else {
                continue;
            };
            loaded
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

    // Shell casing bounces routed onto the shared 6-band LPF buses (zero transient TrackBuilder allocs).
    if let Some(ref mut casing_reader) = casings {
        for ev in casing_reader.read() {
            let Some((ear, yaw)) = pose else {
                continue;
            };
            let offset = ev.pos - ear;
            let dist = offset.length() as f32;
            let max_range = if ev.clip == "artillery/casing_152_clang.ogg" {
                55.0
            } else {
                24.0
            };
            if !dist.is_finite()
                || dist >= max_range
                || !ev.gain.is_finite()
                || ev.gain <= 0.0
            {
                continue;
            }
            let cover = terrain.cover(ear, ev.pos);
            let mix = propagation::path(dist, cover, seated);
            let falloff = (1.0 - dist / max_range).clamp(0.0, 1.0).powi(2);
            let gain = ev.gain * mix.gain * falloff * audio.volumes.for_clip(ev.clip);
            if gain <= 0.001 {
                continue;
            }
            let Some(raw_clip) = load_or_cache_clip(&mut audio, ev.clip, &mut metrics) else {
                continue;
            };
            let pan = propagation::pan(offset, yaw);
            let mut clip = raw_clip
                .volume(Decibels(linear_gain_to_db(gain)))
                .panning(Panning(if pan.is_finite() {
                    pan.clamp(-0.95, 0.95)
                } else {
                    0.0
                }))
                .playback_rate(safe_playback_rate(ev.rate));
            if dist >= 6.0 {
                let delay_s = (dist / SPEED_OF_SOUND_MPS).clamp(0.0, MAX_ACOUSTIC_DELAY_S);
                if delay_s > 0.002 {
                    clip = clip.start_time(Duration::from_secs_f32(delay_s));
                }
            }
            let band_idx = select_ballistic_band(mix.cutoff)
                .max(usize::from(ev.surface_band).min(BALLISTIC_BAND_HZ.len() - 1));
            let audio = &mut *audio;
            if let Some(mgr) = audio.manager.as_mut() {
                let play_res = if let Some(buses) =
                    audio.ballistics.ensure_buses(mgr, audio.room.as_ref())
                    && let Some(tr) = buses.get_mut(band_idx)
                {
                    tr.play(clip).map_err(|e| e.to_string())
                } else {
                    mgr.play(clip).map_err(|e| e.to_string())
                };
                if let Err(err) = play_res {
                    metrics.last_error = Some(err);
                } else {
                    metrics.sounds_played_total = metrics.sounds_played_total.saturating_add(1);
                }
            } else {
                metrics.sounds_played_total = metrics.sounds_played_total.saturating_add(1);
            }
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
                ^ metrics.sounds_played_total) as usize;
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

    #[test]
    fn synth_explosion_tail_is_finite_non_zero_and_click_free() {
        let tail = synth_explosion_tail();
        assert!(tail.frames.len() >= (SAMPLE_RATE as usize) * 2);
        let mut peak = 0.0_f32;
        let mut energy = 0.0_f64;
        for f in tail.frames.iter() {
            assert!(f.left.is_finite() && f.right.is_finite());
            let m = f.left.abs().max(f.right.abs());
            peak = peak.max(m);
            energy += f64::from(f.left * f.left + f.right * f.right);
        }
        assert!(peak > 0.15 && peak <= 1.0, "explosion tail peak={peak}");
        assert!(energy > 10.0, "explosion tail should carry audible rumble energy");
        let first = tail.frames[0].left.abs().max(tail.frames[0].right.abs());
        assert!(first < 0.05, "onset click detected: {first}");
    }

    #[test]
    fn three_layer_explosion_builder_selects_expected_layers_and_bands() {
        let origin = DVec3::new(0.0, 64.0, 0.0);
        // Close frag grenade (15 m): Near Crack + Mid Boom, no Far Tail yet.
        let near_frag = build_explosion_layers(origin, 15.0, 5, 0.18, 0);
        assert_eq!(near_frag.len(), 2);
        assert_eq!(near_frag[0].clip, "grenade/frag_blast.ogg");
        assert_eq!(near_frag[1].clip, "mlrs/impact_grad.ogg");

        // Mid-close heavy HE (45 m): all 3 layers (Near Crack + Mid Boom + OGG Far Tail + Synth Tail).
        let mid_heavy = build_explosion_layers(origin, 45.0, 0, 8.0, 3);
        assert_eq!(mid_heavy.len(), 4);
        assert_eq!(mid_heavy[0].clip, "abrams/impact_pen.ogg");
        assert_eq!(mid_heavy[1].clip, "artillery/impact_heavy_2.ogg");
        assert_eq!(mid_heavy[2].clip, "artillery/impact_heavy.ogg");
        assert!((0.62..=0.76).contains(&mid_heavy[2].rate));
        assert_eq!(mid_heavy[3].clip, SYNTH_EXPLOSION_TAIL_CLIP);

        // Far Shahed (220 m): Mid Boom (`shahed_explosion.ogg`) + Far Tail pair, no Near Crack.
        let far_shahed = build_explosion_layers(origin, 220.0, 4, 25.0, 2);
        assert_eq!(far_shahed.len(), 3);
        assert_eq!(far_shahed[0].clip, "uav/shahed_explosion.ogg");
        assert_eq!(far_shahed[1].clip, "artillery/impact_heavy.ogg");
        assert_eq!(far_shahed[2].clip, SYNTH_EXPLOSION_TAIL_CLIP);

        // Distant horizon artillery (900 m): Far Tail only.
        let horizon = build_explosion_layers(origin, 900.0, 0, 10.0, 0);
        assert_eq!(horizon.len(), 2);
        assert_eq!(horizon[0].clip, "artillery/impact_heavy.ogg");
        assert_eq!(horizon[1].clip, SYNTH_EXPLOSION_TAIL_CLIP);

        // Non-detonation blast waves (e.g. cannon muzzle source_kind=1) emit no explosion layers.
        assert!(build_explosion_layers(origin, 20.0, 1, 2.0, 0).is_empty());
    }

    #[test]
    fn casing_surface_maps_floor_materials_and_shotgun_plastic_hull() {
        assert_eq!(casing_surface_band(CasingSurface::Metal, false), 0);
        assert_eq!(casing_surface_band(CasingSurface::Stone, false), 1);
        assert_eq!(casing_surface_band(CasingSurface::Wood, false), 2);
        assert_eq!(casing_surface_band(CasingSurface::DirtSoft, false), 4);
        // Plastic 12g shotgun hulls route onto band 3 (2.1 kHz) on hard/wood floors.
        assert_eq!(casing_surface_band(CasingSurface::Metal, true), 3);
        assert_eq!(casing_surface_band(CasingSurface::Stone, true), 3);
        assert_eq!(casing_surface_band(CasingSurface::Wood, true), 3);
        assert_eq!(casing_surface_band(CasingSurface::DirtSoft, true), 4);
    }
}
