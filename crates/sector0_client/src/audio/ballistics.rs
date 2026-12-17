//! Distance-delayed, air-absorbed, wall-occluded ballistic audio for small arms,
//! heavy cannons, impacts, ricochets, and supersonic/subsonic bullet flybys.
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;

use bevy::prelude::*;
use glam::DVec3;
use kira::effect::filter::FilterBuilder;
use kira::sound::PlaybackState;
#[cfg(test)]
use kira::sound::static_sound::StaticSoundData;
use kira::sound::static_sound::StaticSoundHandle;
use kira::track::{TrackBuilder, TrackHandle};
use kira::{Decibels, Panning, Tween};
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_client_world::column_store::ColumnStore;

use crate::tactical::physics::{BulletFlybyEvent, SPEED_OF_SOUND_MPS};

use super::{
    AudioMetrics, KiraAudioState, linear_gain_to_db, listener, load_or_cache_clip, propagation,
    safe_playback_rate,
};

const MAX_ACOUSTIC_DELAY_S: f32 = 4.5;
/// Recorded indoor gunshot reflection tails used when the spatial room bus is inactive.
const INDOOR_SHOT_TAILS: [&str; 3] = [
    "weapon/shot_tail_indoor_1.ogg",
    "weapon/shot_tail_indoor_2.ogg",
    "weapon/shot_tail_indoor_3.ogg",
];
/// Six persistent LPF band buses shared by all ballistic shots/explosions/casings so rapid fire
/// and Grad salvos never exhaust Kira's sub-track limit.
pub(super) const BALLISTIC_BAND_HZ: [f64; 6] = [18_000.0, 8_500.0, 4_200.0, 2_100.0, 1_050.0, 480.0];
/// Cap simultaneous active explosion far-tail voices so a 20-rocket Grad salvo never floods Kira
/// with 40+ overlapping long rumble voices.
pub(crate) const MAX_EXPLOSION_TAIL_VOICES: usize = 16;

#[inline]
#[must_use]
pub(crate) fn is_explosion_tail(clip: &str, rate: f32) -> bool {
    (clip == "artillery/impact_heavy_2.ogg" && rate <= 0.60)
        || (clip == "artillery/impact_heavy.ogg" && rate <= 0.78)
}

/// Per-frame 2 m quantized spatial grid cache for `Terrain::cover(ear, pos)`.
/// Multiple layers from the same blast (crack, boom, far tails, debris) share one 288-step DDA
/// instead of tracing 4-5 identical rays; resets each frame or when the ear moves > 1 m.
#[derive(Default)]
pub(crate) struct TerrainCoverCache {
    frame_id: u64,
    ear: Option<DVec3>,
    cells: HashMap<[i32; 3], f32>,
}

impl TerrainCoverCache {
    pub(crate) fn begin_frame(&mut self, frame_id: u64) {
        if self.frame_id != frame_id {
            self.frame_id = frame_id;
            self.ear = None;
            self.cells.clear();
        }
    }

    pub(crate) fn clear(&mut self) {
        self.ear = None;
        self.cells.clear();
    }

    #[inline]
    fn quantize_cell(pos: DVec3) -> [i32; 3] {
        [
            (pos.x * 0.5).floor() as i32,
            (pos.y * 0.5).floor() as i32,
            (pos.z * 0.5).floor() as i32,
        ]
    }

    pub(crate) fn get_or_trace(
        &mut self,
        ear: DVec3,
        pos: DVec3,
        trace: impl FnOnce(DVec3, DVec3) -> f32,
    ) -> f32 {
        if !ear.is_finite() || !pos.is_finite() {
            return 0.0;
        }
        if self.ear.is_none_or(|prev| prev.distance_squared(ear) > 1.0) {
            self.cells.clear();
            self.ear = Some(ear);
        }
        let key = Self::quantize_cell(pos);
        if let Some(&cached) = self.cells.get(&key) {
            return cached;
        }
        let val = trace(ear, pos);
        self.cells.insert(key, val);
        val
    }
}

pub(crate) struct ActiveTailVoice<H> {
    handle: H,
    gain: f32,
    seq: u64,
}

/// Caps active explosion tail voices, evicting the quietest (oldest on tie) on overflow.
pub(crate) struct ExplosionTailPool<H> {
    cap: usize,
    next_seq: u64,
    active: Vec<ActiveTailVoice<H>>,
}

impl<H> Default for ExplosionTailPool<H> {
    fn default() -> Self {
        Self::new(MAX_EXPLOSION_TAIL_VOICES)
    }
}

impl<H> ExplosionTailPool<H> {
    pub(crate) fn new(cap: usize) -> Self {
        Self {
            cap,
            next_seq: 0,
            active: Vec::with_capacity(cap),
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.active.len()
    }

    #[cfg(test)]
    pub(crate) fn active_gains(&self) -> Vec<f32> {
        self.active.iter().map(|v| v.gain).collect()
    }

    pub(crate) fn prune(&mut self, mut is_alive: impl FnMut(&H) -> bool) {
        self.active.retain(|v| is_alive(&v.handle));
    }

    pub(crate) fn stop_all(&mut self, mut stop: impl FnMut(&mut H)) {
        for mut v in self.active.drain(..) {
            stop(&mut v.handle);
        }
    }

    /// Prunes finished tails and ensures room for a new tail of `gain`.
    /// Returns `false` if the pool is full of strictly louder tails (skip incoming quiet tail).
    pub(crate) fn prepare_slot(
        &mut self,
        gain: f32,
        is_alive: impl FnMut(&H) -> bool,
        mut stop: impl FnMut(&mut H),
    ) -> bool {
        if self.cap == 0 {
            return false;
        }
        self.prune(is_alive);
        if self.active.len() < self.cap {
            return true;
        }
        let Some((min_idx, min_voice)) = self
            .active
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| a.gain.total_cmp(&b.gain).then_with(|| a.seq.cmp(&b.seq)))
        else {
            return true;
        };
        if gain < min_voice.gain {
            return false;
        }
        let mut evicted = self.active.swap_remove(min_idx);
        stop(&mut evicted.handle);
        true
    }

    pub(crate) fn record(&mut self, handle: H, gain: f32) {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        self.active.push(ActiveTailVoice { handle, gain, seq });
    }
}

#[inline]
fn room_audio_disabled() -> bool {
    static DISABLED: OnceLock<bool> = OnceLock::new();
    *DISABLED.get_or_init(|| {
        std::env::var_os("SECTOR0_ROOM_AUDIO").as_deref() == Some(std::ffi::OsStr::new("0"))
    })
}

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
/// Far Tail `25..1500 m` layered low-passed real OGGs) using verified on-disk `.ogg` clips.
#[must_use]
pub(crate) fn build_explosion_layers(
    origin: DVec3,
    dist_m: f32,
    source_kind: u8,
    tnt_eq_kg: f32,
    variant_seed: u32,
) -> Vec<BallisticSound> {
    // Detonations (Explosion=0, Shahed=4, Grenade=5) plus Backblast (2) so concussion is never silent.
    if !origin.is_finite()
        || !dist_m.is_finite()
        || !tnt_eq_kg.is_finite()
        || tnt_eq_kg <= 0.0
        || !matches!(source_kind, 0 | 2 | 4 | 5)
    {
        return Vec::new();
    }
    if source_kind == 2 {
        return if dist_m <= 45.0 {
            vec![BallisticSound {
                clip: "abrams/era_detonate.ogg",
                pos: origin,
                max_range_m: 48.0,
                base_gain: 1.05,
                rate: 0.80 + (((variant_seed & 15) as f32) / 15.0) * 0.12,
                enclosure_01: 0.0,
                is_local: false,
            }]
        } else {
            Vec::new()
        };
    }
    let j0 = ((variant_seed & 31) as f32) / 31.0;
    let j1 = (((variant_seed >> 5) & 31) as f32) / 31.0;
    let alt = (variant_seed & 1) == 1;
    let tnt_norm = (tnt_eq_kg / 8.0).clamp(0.0, 1.0);
    let mut layers = Vec::with_capacity(4);

    // Layer 1: Near Crack (0..65 m) вЂ” crisp high-band shock transient.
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
            max_range_m: 72.0,
            base_gain: (1.12 + 0.28 * tnt_norm).clamp(1.08, 1.42),
            rate: 0.94 + j0 * 0.12,
            enclosure_01: 0.0,
            is_local: false,
        });
    }

    // Layer 2: Mid Boom (0..450 m standard, 0..850 m for heavy warheads like 45 kg Shahed / HIMARS).
    let heavy_warhead = source_kind == 4 || tnt_eq_kg >= 15.0;
    let mid_limit_m = if heavy_warhead { 850.0 } else { 450.0 };
    if dist_m <= mid_limit_m {
        let (clip, base_gain, max_range_m) = if source_kind == 4 {
            ("uav/shahed_explosion.ogg", 1.55, 900.0)
        } else if tnt_eq_kg >= 4.0 {
            (
                if alt {
                    "artillery/impact_heavy_2.ogg"
                } else {
                    "artillery/impact_heavy.ogg"
                },
                if heavy_warhead { 1.48 } else { 1.35 },
                if heavy_warhead { 900.0 } else { 450.0 },
            )
        } else {
            let clip = if alt {
                "mlrs/impact_grad_2.ogg"
            } else {
                "mlrs/impact_grad.ogg"
            };
            let gain = if source_kind == 5 { 0.96 } else { 1.24 };
            (clip, gain, 450.0)
        };
        layers.push(BallisticSound {
            clip,
            pos: origin,
            max_range_m,
            base_gain,
            rate: 0.94 + j1 * 0.10,
            enclosure_01: 0.0,
            is_local: false,
        });
    }

    // Layer 3: Far Tail (25..1500 m) — pitched-down low-passed impact + delayed sub-rumble real tail.
    // Lower threshold to 0.015 kg so F-1 / VOG-17 grenades also carry realistic distant thunder tails.
    if (25.0..=1_500.0).contains(&dist_m) && tnt_eq_kg >= 0.015 {
        let tail_gain_a = if heavy_warhead {
            (1.12 + 0.24 * tnt_norm).clamp(1.12, 1.36)
        } else {
            (0.52 + 0.48 * tnt_norm).clamp(0.45, 1.10)
        };
        let tail_gain_b = if heavy_warhead {
            (1.06 + 0.22 * tnt_norm).clamp(1.06, 1.28)
        } else {
            (0.45 + 0.45 * tnt_norm).clamp(0.40, 0.95)
        };
        layers.push(BallisticSound {
            clip: "artillery/impact_heavy.ogg",
            pos: origin,
            max_range_m: 1_500.0,
            base_gain: tail_gain_a,
            rate: 0.62 + j0 * 0.14,
            enclosure_01: 0.0,
            is_local: false,
        });
        layers.push(BallisticSound {
            clip: "artillery/impact_heavy_2.ogg",
            pos: origin,
            max_range_m: 1_500.0,
            base_gain: tail_gain_b,
            rate: 0.48 + j1 * 0.10,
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
    let heavy_blast = base_gain >= 1.25;
    let ref_dist = if heavy_blast {
        (max_range_m * 0.085).clamp(16.0, 82.0)
    } else {
        (max_range_m * 0.065).clamp(8.0, 65.0)
    };
    let spread_exp = if heavy_blast { 0.90 } else { 1.18 };
    let inv_dist = 1.0 / (1.0 + (dist / ref_dist).powf(spread_exp));
    let tail = (1.0 - (dist / max_range_m).powi(2)).clamp(0.0, 1.0);
    let cover = wall_cover.clamp(0.0, 4.0);
    // Strong blasts (`base_gain > 1.05`) diffract around crater lips & city buildings much better
    // than small-arms cracks so a distant Shahed or shell never drops silent behind urban cover.
    let eff_cover = if heavy_blast {
        cover * 0.40
    } else if base_gain > 1.05 {
        cover * 0.55
    } else {
        cover
    };
    let wall_gain = if heavy_blast {
        1.0 - (eff_cover * 0.11).min(0.45)
    } else {
        1.0 - (eff_cover * 0.15).min(0.68)
    };
    let cab_gain = if seated { 0.48 } else { 1.0 };
    let max_gain = if base_gain > 1.05 { 1.0 } else { 0.76 };
    let scale = if heavy_blast {
        0.96
    } else if base_gain > 1.05 {
        0.92
    } else {
        0.76
    };
    let gain = (base_gain * scale * inv_dist * tail * wall_gain * cab_gain).clamp(0.0, max_gain);

    let air_cutoff = 17_500.0 / (1.0 + (dist / if heavy_blast { 95.0 } else { 72.0 }).powf(1.35));
    let wall_cutoff = (if heavy_blast { 0.44_f32 } else { 0.30_f32 })
        .powf((eff_cover / 2.1).clamp(0.0, 2.0));
    let cab_cutoff = if seated { 0.34 } else { 1.0 };
    let cutoff_hz = f64::from((air_cutoff * wall_cutoff * cab_cutoff).clamp(260.0, 17_500.0));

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

#[derive(Default)]
pub(crate) struct BallisticAudio {
    local_returns: std::collections::VecDeque<StaticSoundHandle>,
    buses: Option<[TrackHandle; 6]>,
    buses_with_room: bool,
    pub(crate) cover_cache: TerrainCoverCache,
    pub(crate) explosion_tails: ExplosionTailPool<StaticSoundHandle>,
}

impl BallisticAudio {
    pub(crate) fn reset_active_state(&mut self) {
        for mut tail in self.local_returns.drain(..) {
            tail.stop(Tween::default());
        }
        self.cover_cache.clear();
        self.explosion_tails.stop_all(|h| h.stop(Tween::default()));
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
                // Reserve enough direct voices for overlapping long shots plus nearby impacts.
                let mut builder =
                    TrackBuilder::new().sound_capacity(if idx == 0 { 96 } else { 64 });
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

// These tracks contain only the decay of real recordings. The room bus
// already supplies the strongest reflections in an enclosed space.
fn shot_return(enclosure: f32, room_bus: bool) -> (&'static str, f32) {
    let enc = if enclosure.is_finite() {
        enclosure.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if enc > 0.45 {
        let level = if room_bus { 0.22 } else { 0.32 };
        (super::arsenal::ROOM, enc * level)
    } else {
        (super::arsenal::FIELD, (1.0 - enc) * 0.19)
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
                audio
                    .ballistics
                    .cover_cache
                    .get_or_trace(ear, ev.pos, |a, b| terrain.cover(a, b))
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
        let is_tail = is_explosion_tail(ev.clip, ev.rate);
        // Far-tail explosion layers always sit inside the low-pass rumble bands (480..1050 Hz).
        if ev.clip == "artillery/impact_heavy_2.ogg" && ev.rate <= 0.60 {
            ac.cutoff_hz = ac.cutoff_hz.min(480.0);
            ac.delay_s = (ac.delay_s + 0.12).min(MAX_ACOUSTIC_DELAY_S);
        } else if ev.clip == "artillery/impact_heavy.ogg" && ev.rate <= 0.78 {
            ac.cutoff_hz = ac.cutoff_hz.min(1_050.0);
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

        let studio_shot = ev.is_local && super::is_premixed_pd3_shot(ev.clip);
        let local_return = if studio_shot && !room_audio_disabled() {
            let (path, gain) = shot_return(ev.enclosure_01, audio.room.is_some());
            load_or_cache_clip(&mut audio, path, &mut metrics).map(|data| {
                data.volume(Decibels(linear_gain_to_db(ac.gain * gain)))
                    .start_time(Duration::from_millis(44))
            })
        } else {
            None
        };
        // Legacy unsuppressed shots already have explicit tails in control.rs.
        // Only add the fallback slap to remote sounds when the room bus is down.
        let slap_clip = if !ev.is_local
            && ac.indoor_slap_gain > 0.02
            && audio.room.is_none()
            && !room_audio_disabled()
            && !super::is_premixed_pd3_shot(ev.clip)
        {
            let tail_path =
                INDOOR_SHOT_TAILS[(metrics.sounds_played_total as usize) % INDOOR_SHOT_TAILS.len()];
            load_or_cache_clip(&mut audio, tail_path, &mut metrics).map(|tail_data| {
                let mut s = tail_data
                    .volume(Decibels(linear_gain_to_db(ac.indoor_slap_gain * 0.65)))
                    .panning(Panning(ac.pan * 0.5));
                if ac.delay_s > 0.002 {
                    s = s.start_time(Duration::from_secs_f32(ac.delay_s));
                }
                s
            })
        } else {
            None
        };

        let band_idx = if ev.is_local && ac.cutoff_hz >= 17_000.0 {
            0
        } else {
            select_ballistic_band(ac.cutoff_hz)
        };
        let audio = &mut *audio;
        if let Some(mgr) = audio.manager.as_mut() {
            if is_tail
                && !audio.ballistics.explosion_tails.prepare_slot(
                    ac.gain,
                    |h| h.state() != PlaybackState::Stopped,
                    |h| {
                        h.stop(Tween {
                            duration: Duration::from_millis(40),
                            ..Default::default()
                        });
                    },
                )
            {
                continue;
            }
            let play_res = if let Some(buses) =
                audio.ballistics.ensure_buses(mgr, audio.room.as_ref())
            {
                let tr = &mut buses[band_idx];
                tr.play(clip).map_err(|e| e.to_string()).map(|handle| {
                    if let Some(slap) = slap_clip {
                        let _ = tr.play(slap);
                    }
                    handle
                })
            } else {
                mgr.play(clip).map_err(|e| e.to_string()).map(|handle| {
                    if let Some(slap) = slap_clip {
                        let _ = mgr.play(slap);
                    }
                    handle
                })
            };
            match play_res {
                Ok(handle) => {
                    // Allow reflected sound to build up across several rounds.
                    // Fade only old reflections, never a direct shot or the last echo.
                    if let Some(data) = local_return
                        && let Ok(next) = mgr.play(data)
                    {
                        let echoes = &mut audio.ballistics.local_returns;
                        echoes.retain(|voice| voice.state() != PlaybackState::Stopped);
                        echoes.push_back(next);
                        if echoes.len() > 12 && let Some(mut previous) = echoes.pop_front() {
                            previous.stop(Tween {
                                duration: Duration::from_millis(155),
                                ..Default::default()
                            });
                        }
                    }
                    if is_tail {
                        audio.ballistics.explosion_tails.record(handle, ac.gain);
                    }
                    metrics.sounds_played_total = metrics.sounds_played_total.saturating_add(1);
                }
                Err(err) => {
                    tracing::warn!(%err, clip = ev.clip, band_idx, "failed to play ballistic audio via kira");
                    metrics.last_error = Some(err);
                }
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
            let cover = audio
                .ballistics
                .cover_cache
                .get_or_trace(ear, ev.pos, |a, b| terrain.cover(a, b));
            let mix = propagation::path(dist, cover, seated);
            let falloff = (1.0 - dist / max_range).clamp(0.0, 1.0).powi(2);
            // Local spent cases can ping the floor several times while the
            // main shot is decaying. Keep them behind its quieter detail.
            let accent = if ev.clip.starts_with("weapon/casing_") { 0.48 } else { 1.0 };
            let gain = accent * ev.gain * mix.gain * falloff * audio.volumes.for_clip(ev.clip);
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
    // Missing recordings stay silent instead of adding a synthetic whistle.
    if let Some(ref mut flyby_reader) = flybys {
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
            let Some(base) = load_or_cache_clip(&mut audio, clip_path, &mut metrics) else {
                continue;
            };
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

    fn render_local_ak(master: u8, weapons: u8, shots: usize) -> Vec<f32> {
        use super::super::{AudioVolumeMix, arsenal, output::Output, propagation::capture::Capture};
        use kira::{AudioManager, AudioManagerSettings};
        use std::sync::{Arc, atomic::AtomicU32};
        // A real stereo render with the same game gain curve, room send and
        // output limiter as the desktop client. No system sound device.
        let master = AudioVolumeMix::from_percent(master);
        let weapons = AudioVolumeMix::from_percent(weapons);
        let mut settings = AudioManagerSettings::default();
        settings.main_track_builder.add_built_effect(Box::new(Output::new(
            Arc::new(AtomicU32::new(master.to_bits())),
        )));
        let mut manager = AudioManager::<Capture>::new(settings).unwrap();
        let mut mixer = BallisticAudio::default();
        let room = super::super::environment::Bus::install(&mut manager).unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../client/src/main/resources/assets/sector0/sounds");
        let bank = arsenal::bank("ak12_2023").unwrap();
        let mut frames = Vec::new();
        let ac = compute_ballistic_acoustics(DVec3::ZERO, 0., 520., bank.gain, 0., 0., false, true);
        let mut next = 0usize;
        for i in 0..250 {
            if next < shots && i == (next * 6000 + 325) / 650 {
                let clip = bank.shot(next % 2);
                next += 1;
                let raw = StaticSoundData::from_file(root.join(clip)).unwrap();
                let data = super::super::shape_gunshot_punch_if_applicable(clip, raw)
                    .volume(Decibels(linear_gain_to_db(ac.gain * weapons)))
                    .panning(Panning(ac.pan));
                let buses = mixer.ensure_buses(&mut manager, Some(&room)).unwrap();
                buses[0].play(data).unwrap();
            }
            let renderer = manager.backend_mut().0.as_mut().unwrap();
            renderer.on_start_processing();
            let mut chunk = [0.0; 960];
            renderer.process(&mut chunk, 2);
            frames.extend_from_slice(&chunk);
        }
        assert_eq!(next, shots);
        frames
    }

    #[test]
    fn local_ak_ten_rounds_preserve_decay_without_clipping() {
        for (master, weapons, ceiling) in [(80, 65, 0.80), (100, 100, 0.96)] {
            let frames = render_local_ak(master, weapons, 10);
            assert!(frames.iter().all(|v| v.is_finite() && v.abs() < ceiling));
            let peak = frames.iter().map(|x| x.abs()).fold(0.0_f32, f32::max);
            let tail = &frames[1730 * 96..1930 * 96];
            let rms = (tail.iter().map(|x| x * x).sum::<f32>() / tail.len() as f32).sqrt();
            eprintln!("AK 10 shots {master}/{weapons} peak={peak} decay={rms}");
            assert!(rms > 0.002);
        }
    }

    #[test]
    fn local_ak_has_attack_body_and_decay_through_real_kira_and_hud() {
        let frames = render_local_ak(80, 65, 4);
        let rms = |start: usize, end: usize| {
            let samples = &frames[start * 96..end * 96];
            (samples.iter().map(|x| x*x).sum::<f32>() / samples.len() as f32).sqrt()
        };
        let peak = frames.iter().map(|x| x.abs()).fold(0.0_f32, f32::max);
        let attack = rms(0, 80);
        let body = rms(450, 570);
        let decay = rms(800, 990);
        eprintln!("AK mix peak={peak} attack={attack} body={body} decay={decay}");
        assert!(peak < 0.81 && attack > 0.068);
        assert!(body > 0.023 && decay > 0.005 && body > decay);
        assert!(rms(1500, 1700) < decay);
    }

    #[test]
    fn local_reflections_use_recorded_space_and_leave_headroom_for_the_room_bus() {
        let (open, open_gain) = shot_return(0.1, true);
        let (room, room_gain) = shot_return(0.9, true);
        assert_eq!(open, crate::audio::arsenal::FIELD);
        assert_eq!(room, crate::audio::arsenal::ROOM);
        assert!(open_gain < 0.25 && room_gain < shot_return(0.9, false).1);
        assert!(shot_return(f32::NAN, false).1.is_finite());
    }

    #[test]
    fn recorded_flybys_and_reflections_are_decodable() {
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
        for rel in INDOOR_SHOT_TAILS
            .iter()
            .copied()
            .chain(NEAR_CRACKS)
            .chain(MID_CRACKS)
            .chain(SUBSONIC_WHIZ)
            .chain([crate::audio::arsenal::FIELD, crate::audio::arsenal::ROOM])
            .chain(["artillery/impact_heavy.ogg", "artillery/impact_heavy_2.ogg"])
        {
            let data = StaticSoundData::from_file(sounds_root.join(rel))
                .unwrap_or_else(|e| panic!("decode {rel}: {e}"));
            assert!(!data.frames.is_empty(), "{rel}");
            assert!(data.duration().as_secs_f64() > 0.05, "{rel}");
        }
        assert_eq!(select_ballistic_band(18_000.0), 0);
        assert_eq!(select_ballistic_band(4_200.0), 2);
        assert_eq!(select_ballistic_band(400.0), 5);
        let hot = compute_ballistic_acoustics(DVec3::ZERO, 0.0, 520.0, 1.5, 0.0, 1.0, false, true);
        assert!(hot.gain <= 0.80, "ballistic gain must stay under 0.80 limiter knee: {}", hot.gain);
    }

    #[test]
    fn three_layer_explosion_builder_selects_expected_layers_and_bands() {
        let origin = DVec3::new(0.0, 64.0, 0.0);
        // Close frag grenade (15 m): Near Crack + Mid Boom, no Far Tail yet.
        let near_frag = build_explosion_layers(origin, 15.0, 5, 0.18, 0);
        assert_eq!(near_frag.len(), 2);
        assert_eq!(near_frag[0].clip, "grenade/frag_blast.ogg");
        assert_eq!(near_frag[1].clip, "mlrs/impact_grad.ogg");

        // Mid-close heavy HE (45 m): all 3 layers (Near Crack + Mid Boom + layered real Far Tails).
        let mid_heavy = build_explosion_layers(origin, 45.0, 0, 8.0, 3);
        assert_eq!(mid_heavy.len(), 4);
        assert_eq!(mid_heavy[0].clip, "abrams/impact_pen.ogg");
        assert_eq!(mid_heavy[1].clip, "artillery/impact_heavy_2.ogg");
        assert_eq!(mid_heavy[2].clip, "artillery/impact_heavy.ogg");
        assert!((0.62..=0.76).contains(&mid_heavy[2].rate));
        assert_eq!(mid_heavy[3].clip, "artillery/impact_heavy_2.ogg");
        assert!((0.48..=0.58).contains(&mid_heavy[3].rate));

        // Far Shahed (220 m): Mid Boom (`shahed_explosion.ogg`) + Far Tail pair, no Near Crack.
        let far_shahed = build_explosion_layers(origin, 220.0, 4, 25.0, 2);
        assert_eq!(far_shahed.len(), 3);
        assert_eq!(far_shahed[0].clip, "uav/shahed_explosion.ogg");
        assert_eq!(far_shahed[1].clip, "artillery/impact_heavy.ogg");
        assert_eq!(far_shahed[2].clip, "artillery/impact_heavy_2.ogg");
        assert!((0.48..=0.58).contains(&far_shahed[2].rate));

        // Distant horizon artillery (900 m): Far Tail pair only.
        let horizon = build_explosion_layers(origin, 900.0, 0, 10.0, 0);
        assert_eq!(horizon.len(), 2);
        assert_eq!(horizon[0].clip, "artillery/impact_heavy.ogg");
        assert_eq!(horizon[1].clip, "artillery/impact_heavy_2.ogg");
        assert!((0.48..=0.58).contains(&horizon[1].rate));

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

    #[test]
    fn terrain_cover_cache_hits_within_2m_cell_and_resets_next_frame_or_ear_move() {
        let mut cache = TerrainCoverCache::default();
        cache.begin_frame(1);

        let ear = DVec3::new(0.0, 65.5, 0.0);
        let mut traces = 0usize;

        // First explosion layer at (10.2, 64.1, -5.3) runs the DDA once.
        let c1 = cache.get_or_trace(ear, DVec3::new(10.2, 64.1, -5.3), |_, _| {
            traces += 1;
            1.75
        });
        assert!((c1 - 1.75).abs() < 1e-6);
        assert_eq!(traces, 1);

        // Nearby layer inside the same 2 m quantized cell [5, 32, -3] reuses cached value.
        let c2 = cache.get_or_trace(ear, DVec3::new(11.9, 65.8, -4.1), |_, _| {
            traces += 1;
            9.99
        });
        assert!((c2 - 1.75).abs() < 1e-6);
        assert_eq!(traces, 1, "same 2 m cell within same frame must hit cache");

        // Adjacent 2 m cell [6, 32, -3] runs a fresh trace.
        let c3 = cache.get_or_trace(ear, DVec3::new(12.1, 64.1, -5.3), |_, _| {
            traces += 1;
            2.50
        });
        assert!((c3 - 2.50).abs() < 1e-6);
        assert_eq!(traces, 2);

        // Small ear movement (0.5 m <= 1 m) keeps cache valid.
        let c4 = cache.get_or_trace(ear + DVec3::new(0.5, 0.0, 0.0), DVec3::new(10.5, 64.5, -5.0), |_, _| {
            traces += 1;
            0.0
        });
        assert!((c4 - 1.75).abs() < 1e-6);
        assert_eq!(traces, 2);

        // Ear moving > 1 m invalidates cached cells immediately.
        let c5 = cache.get_or_trace(ear + DVec3::new(1.5, 0.0, 0.0), DVec3::new(10.5, 64.5, -5.0), |_, _| {
            traces += 1;
            0.85
        });
        assert!((c5 - 0.85).abs() < 1e-6);
        assert_eq!(traces, 3);

        // Next frame resets the cache even when ear and target positions are unchanged.
        cache.begin_frame(2);
        let c6 = cache.get_or_trace(ear + DVec3::new(1.5, 0.0, 0.0), DVec3::new(10.5, 64.5, -5.0), |_, _| {
            traces += 1;
            0.40
        });
        assert!((c6 - 0.40).abs() < 1e-6);
        assert_eq!(traces, 4);
    }

    #[test]
    fn explosion_tail_voice_cap_evicts_quietest_and_stays_within_limit() {
        // Verify explosion tail classifier distinguishes Layer 3 Far Tails from Near/Mid layers.
        let layers = build_explosion_layers(DVec3::new(0.0, 64.0, 0.0), 45.0, 0, 8.0, 3);
        assert_eq!(layers.len(), 4);
        assert!(!is_explosion_tail(layers[0].clip, layers[0].rate));
        assert!(!is_explosion_tail(layers[1].clip, layers[1].rate));
        assert!(is_explosion_tail(layers[2].clip, layers[2].rate));
        assert!(is_explosion_tail(layers[3].clip, layers[3].rate));

        struct MockTail {
            id: usize,
            alive: bool,
        }

        let mut pool: ExplosionTailPool<MockTail> = ExplosionTailPool::default();
        let mut evicted_ids = Vec::new();

        // Simulate a 20-rocket Grad salvo (40 explosion tail voices) with increasing gains.
        for i in 0..40usize {
            let gain = 0.10 + (i as f32) * 0.02;
            let admitted = pool.prepare_slot(
                gain,
                |h| h.alive,
                |h| {
                    h.alive = false;
                    evicted_ids.push(h.id);
                },
            );
            assert!(admitted);
            pool.record(MockTail { id: i, alive: true }, gain);
            assert!(
                pool.len() <= MAX_EXPLOSION_TAIL_VOICES,
                "active tails {} exceeded cap {}",
                pool.len(),
                MAX_EXPLOSION_TAIL_VOICES
            );
        }
        assert_eq!(pool.len(), MAX_EXPLOSION_TAIL_VOICES);
        // The 24 quietest tails (ids 0..24) must have been evicted in ascending loudness order.
        assert_eq!(evicted_ids.len(), 40 - MAX_EXPLOSION_TAIL_VOICES);
        let expected_evicted: Vec<usize> = (0..(40 - MAX_EXPLOSION_TAIL_VOICES)).collect();
        assert_eq!(evicted_ids, expected_evicted);

        // Surviving 16 tails must be the loudest (gains >= 0.10 + 24 * 0.02 = 0.58).
        let min_surviving = pool
            .active_gains()
            .into_iter()
            .fold(f32::INFINITY, f32::min);
        assert!((min_surviving - 0.58).abs() < 1e-5, "min_surviving={min_surviving}");

        // A strictly quieter distant rumble must be skipped rather than evicting a loud active tail.
        let mut extra_evictions = 0usize;
        let quiet_admitted = pool.prepare_slot(
            0.05,
            |h| h.alive,
            |_| extra_evictions += 1,
        );
        assert!(!quiet_admitted);
        assert_eq!(extra_evictions, 0);
        assert_eq!(pool.len(), MAX_EXPLOSION_TAIL_VOICES);
    }

    #[test]
    fn distant_shahed_detonation_remains_clearly_audible_behind_city_cover() {
        use super::super::{AudioVolumeMix, output::Output, propagation::capture::Capture};
        use kira::{AudioManager, AudioManagerSettings};
        use std::sync::{Arc, atomic::AtomicU32};

        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../client/src/main/resources/assets/sector0/sounds");
        let origin = DVec3::new(150.0, 64.0, 0.0);
        let layers = build_explosion_layers(origin, 150.0, 4, 45.0, 7);
        assert_eq!(layers.len(), 3);
        assert_eq!(layers[0].clip, "uav/shahed_explosion.ogg");

        let weapons = AudioVolumeMix::from_percent(75);
        let mut settings = AudioManagerSettings::default();
        settings.main_track_builder.add_built_effect(Box::new(Output::new(
            Arc::new(AtomicU32::new(1.0_f32.to_bits())),
        )));
        let mut manager = AudioManager::<Capture>::new(settings).unwrap();
        let mut mixer = BallisticAudio::default();
        let buses = mixer.ensure_buses(&mut manager, None).unwrap();

        for layer in layers {
            let mut ac = compute_ballistic_acoustics(
                origin,
                0.0,
                layer.max_range_m,
                layer.base_gain,
                3.5,
                0.0,
                false,
                false,
            );
            ac.gain *= weapons;
            assert!(
                ac.audible && ac.gain >= 0.14,
                "distant Shahed layer {} too quiet behind urban cover: gain={}",
                layer.clip,
                ac.gain
            );
            let raw = StaticSoundData::from_file(root.join(layer.clip))
                .unwrap_or_else(|e| panic!("decode {}: {e}", layer.clip));
            let clip = raw
                .volume(Decibels(linear_gain_to_db(ac.gain)))
                .panning(Panning(ac.pan))
                .playback_rate(safe_playback_rate(layer.rate))
                .start_time(Duration::from_secs_f32(ac.delay_s));
            let band = select_ballistic_band(ac.cutoff_hz);
            buses[band].play(clip).unwrap();
        }
        // Render 1.5 s (delay is 150/343 = 0.437 s) and confirm clear physical arrival after delay.
        let mut frames = Vec::new();
        for _ in 0..150 {
            let renderer = manager.backend_mut().0.as_mut().unwrap();
            renderer.on_start_processing();
            let mut chunk = [0.0; 960];
            renderer.process(&mut chunk, 2);
            frames.extend_from_slice(&chunk);
        }
        let pre_peak = frames[..38 * 960]
            .iter()
            .map(|x| x.abs())
            .fold(0.0_f32, f32::max);
        let post_peak = frames[42 * 960..]
            .iter()
            .map(|x| x.abs())
            .fold(0.0_f32, f32::max);
        let post_rms = (frames[44 * 960..110 * 960]
            .iter()
            .map(|x| x * x)
            .sum::<f32>()
            / (66 * 960) as f32)
            .sqrt();
        eprintln!("Shahed 150m behind walls: pre_peak={pre_peak:.5} post_peak={post_peak:.4} post_rms={post_rms:.4}");
        assert!(pre_peak < 1e-4, "must respect speed-of-sound delay before arrival");
        assert!(post_peak > 0.12, "distant Shahed boom must ring out clearly: peak={post_peak}");
        assert!(post_rms > 0.02, "distant Shahed boom must sustain audible rumble: rms={post_rms}");
    }
}
