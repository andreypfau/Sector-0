//! Propagation of recorded sources through the client block world.
//! Times are seconds, distances are blocks (one metre).
use glam::{DVec3, IVec3};
use kira::{
    AudioManager, Decibels, Panning, Tween,
    backend::Backend,
    effect::filter::{FilterBuilder, FilterHandle},
    sound::static_sound::{StaticSoundData, StaticSoundHandle},
    track::{TrackBuilder, TrackHandle},
};
use mcrs_minecraft_block::definition::{BlockStateFlags, Blocks};
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::BlockPos;
use std::collections::{HashMap, VecDeque};

use super::{linear_gain_to_db, safe_playback_rate};
use crate::tactical::physics::SPEED_OF_SOUND_MPS;

const C: f64 = SPEED_OF_SOUND_MPS as f64;
const RANGE: f64 = 155.0;
const MEMORY: f64 = RANGE / C + 0.15;

/// Per-UAV acoustic propagation parameters `(max_range_m, ref_dist_m, air_absorb_ref_m)`.
/// Long-range fixed-wing loitering munitions (Shahed 2-stroke moped engine, Lancet pusher whine)
/// carry physically delayed, Doppler-shifted, air-absorbed waves across 500-1200 m instead of
/// cutting off at the 155 m quadcopter range.
pub(super) fn acoustic_profile(spec: &str) -> (f64, f32, f32) {
    match spec {
        "shahed_136" => (1200.0, 38.0, 185.0),
        "lancet_3" => (540.0, 22.0, 115.0),
        _ => (RANGE, 8.0, 58.0),
    }
}

pub(super) fn max_range(spec: &str) -> f64 {
    acoustic_profile(spec).0
}

fn memory_for(spec: &str) -> f64 {
    max_range(spec) / C + 0.25
}

#[derive(Clone, Copy, Debug)]
struct Sample {
    time: f64,
    pos: DVec3,
    vel: DVec3,
    rpm: f32,
}

#[derive(Default)]
struct History {
    frames: VecDeque<Sample>,
}

impl History {
    fn push_with_memory(&mut self, time: f64, pos: DVec3, vel: DVec3, rpm: f32, memory_s: f64) {
        if let Some(last) = self.frames.back() {
            let dt = time - last.time;
            // Do not play a phantom flyby across a teleport or a reused entity id.
            // Tolerate frame hitches up to 2.5 s so chunk/shader stutters never silence a flying UAV.
            if !(0.0..=2.5).contains(&dt) || pos.distance(last.pos) > 25. + 220. * dt.max(0.05) {
                self.frames.clear();
            }
        }
        // Keep both the newest point and a fixed density of older points.
        if self.frames.len() >= 2
            && self
                .frames
                .get(self.frames.len() - 2)
                .is_some_and(|p| time - p.time < 0.015)
        {
            self.frames.pop_back();
        }
        self.frames.push_back(Sample {
            time,
            pos,
            vel,
            rpm,
        });
        while self.frames.front().is_some_and(|v| time - v.time > memory_s) {
            self.frames.pop_front();
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    fn push(&mut self, time: f64, pos: DVec3, vel: DVec3, rpm: f32) {
        self.push_with_memory(time, pos, vel, rpm, MEMORY);
    }

    fn arrive(&self, now: f64, ear: DVec3) -> Option<Sample> {
        // Solve emission_time + distance(emitter_then, listener_now)/c = now.
        // Removing the entity stops emissions, but leaves the last wave in transit.
        let mut newer = None;
        for &s in self.frames.iter().rev() {
            let age = now - s.time - s.pos.distance(ear) / C;
            if age >= -1e-8 {
                let Some((b, late)): Option<(Sample, f64)> = newer else {
                    return (age < 0.012).then_some(s);
                };
                let k = (age / (age - late).max(1e-8)).clamp(0., 1.);
                return Some(Sample {
                    time: s.time + (b.time - s.time) * k,
                    pos: s.pos.lerp(b.pos, k),
                    vel: s.vel.lerp(b.vel, k),
                    rpm: s.rpm + (b.rpm - s.rpm) * k as f32,
                });
            }
            newer = Some((s, age));
        }
        None
    }
}

fn shift(offset: DVec3, source: DVec3, listener: DVec3) -> f32 {
    let n = offset.normalize_or_zero();
    let radial = |v: DVec3| v.dot(n).clamp(-130., 130.);
    ((C + radial(listener)) / (C + radial(source))).clamp(0.65, 1.55) as f32
}

pub(super) fn pan(offset: DVec3, yaw: f32) -> f32 {
    let (sin, cos) = yaw.to_radians().sin_cos();
    let right = DVec3::new(-f64::from(cos), 0., -f64::from(sin));
    (right.dot(offset) / offset.length().max(1.)).clamp(-0.94, 0.94) as f32
}

// Traverse the segment once; grazing a block corner should muffle the sound
// less than going through the entire block. Unknown chunks are treated as air.
fn trace(a: DVec3, b: DVec3, mut density: impl FnMut(IVec3) -> f32) -> f32 {
    let mut covered = 0.;
    walk(a, b, |cell, _, length| {
        covered += density(cell) * length;
        covered >= 4.
    });
    covered.min(4.)
}

/// Visit each crossed voxel with entry distance and length inside it, in metres.
/// A room probe stops at its first surface, a direct path sums the obstructions.
pub(super) fn walk(a: DVec3, b: DVec3, mut stop: impl FnMut(IVec3, f32, f32) -> bool) {
    let delta = b - a;
    let length = delta.length();
    if !(0.001..=RANGE + 1.).contains(&length) || a.abs().max_element() > 1e9 {
        return;
    }
    let mut cell = a.floor().as_ivec3();
    let mut next = DVec3::splat(f64::INFINITY);
    let mut stride = next;
    let mut step = IVec3::ZERO;
    for axis in 0..3 {
        let v = delta[axis];
        if v.abs() > 1e-9 {
            step[axis] = if v > 0. { 1 } else { -1 };
            stride[axis] = 1. / v.abs();
            next[axis] = (f64::from(cell[axis]) + if v > 0. { 1. } else { 0. } - a[axis]) / v;
        }
    }
    let mut t = 0.;
    for _ in 0..288 {
        let axis = if next.x <= next.y && next.x <= next.z {
            0
        } else if next.y <= next.z {
            1
        } else {
            2
        };
        let end = next[axis].min(1.);
        if (end > t && stop(cell, (t * length) as f32, ((end - t) * length) as f32)) || end >= 1. {
            break;
        }
        t = end;
        next[axis] += stride[axis];
        cell[axis] += step[axis];
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Terrain<'a>(pub Option<(&'a ColumnStore, &'a Blocks)>);
impl<'a> Terrain<'a> {
    /// Name for reflections, effective wall depth for transmission.
    pub fn surface(self, cell: IVec3) -> Option<(&'a str, f32)> {
        let (cols, blocks) = self.0?;
        let id = cols.block(BlockPos::new(cell.x, cell.y, cell.z)).ok()?;
        let state = blocks.state(id);
        if state.flags.contains(BlockStateFlags::IS_AIR) {
            return None;
        }
        let owner = blocks.owner(id)?;
        let name = owner.identifier.path();
        let depth = if name.contains("leaves") || name.contains("bush") || name.contains("vine") || name.contains("azalea") {
            0.08
        } else if state.flags.contains(BlockStateFlags::IS_SOLID_RENDER) {
            1.
        } else if state.fluid.is_some() {
            0.48
        } else if blocks.shape(state.collision_shape).is_empty()
            || owner
                .value_of(id, "open")
                .is_some_and(|v| v.renders_to("true"))
        {
            // Open doors still own a thin collision shape at the hinge.
            return None;
        } else if name.ends_with("_door") || name.ends_with("_trapdoor") {
            0.65
        } else {
            0.34
        };
        Some((name, depth))
    }

    pub fn cover(self, a: DVec3, b: DVec3) -> f32 {
        if self.0.is_none() {
            return 0.;
        }
        // For high-altitude long-range UAVs (>140 m), trace near-listener structures (buildings/roofs)
        // along the first 140 m toward the airborne source so occlusion stays O(1) and accurate.
        let delta = b - a;
        let len = delta.length();
        let end = if len > 140.0 {
            a + delta * (140.0 / len)
        } else {
            b
        };
        trace(a, end, |c| self.surface(c).map_or(0., |(_, depth)| depth))
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Path {
    pub gain: f32,
    pub cutoff: f64,
}

pub(super) fn path_with_profile(
    distance: f32,
    cover: f32,
    cabin: bool,
    max_range_m: f32,
    ref_dist_m: f32,
    air_ref_m: f32,
) -> Path {
    // Physical spherical spreading beyond near-field ref_dist + atmospheric high-frequency absorption.
    let fade = (1. - (distance / max_range_m.max(1.0)).powi(4)).max(0.);
    let loss = cover + if cabin { 1.15 } else { 0. };
    // High-altitude long-range UAV engines diffract around rooftops/trees better than ground motors.
    let (occ_k, cutoff_k) = if max_range_m > 300.0 {
        (0.36, 3.2)
    } else {
        (0.94, 10.0)
    };
    let gain = fade / (1. + (distance / ref_dist_m.max(1.0)).powi(2)).sqrt() * (-occ_k * loss).exp();
    let air = 17600. / (1. + (distance / air_ref_m.max(1.0)).powf(1.35));
    Path {
        gain,
        cutoff: f64::from((air / (1. + cutoff_k * loss)).clamp(310., 17600.)),
    }
}

pub(super) fn path(distance: f32, cover: f32, cabin: bool) -> Path {
    path_with_profile(distance, cover, cabin, RANGE as f32, 8.0, 58.0)
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Voice {
    pub id: u32,
    pub clip: &'static str,
    pub gain: f32,
    pub pan: f32,
    pub pitch: f32,
    pub cutoff: f64,
    pub delay: f32,
    pub cover: f32,
}

struct Emitter {
    spec: String,
    history: History,
    cover: f32,
    next_trace: f64,
}

#[derive(Default)]
pub(super) struct Field {
    sources: HashMap<u32, Emitter>,
    ear: Option<(DVec3, f64)>,
    velocity: DVec3,
}

impl Field {
    pub fn emit(&mut self, now: f64, id: u32, spec: &str, pos: DVec3, velocity: DVec3, rpm: f32) {
        if !pos.is_finite() || !velocity.is_finite() || !rpm.is_finite() || !now.is_finite() {
            return;
        }
        let s = self.sources.entry(id).or_insert_with(|| Emitter {
            spec: spec.to_owned(),
            history: History::default(),
            cover: 0.,
            next_trace: 0.,
        });
        if s.spec != spec {
            spec.clone_into(&mut s.spec);
            s.history.frames.clear();
            s.next_trace = 0.;
        }
        let mem = memory_for(spec);
        s.history.push_with_memory(now, pos, velocity, rpm, mem);
    }
    pub fn listen(
        &mut self,
        now: f64,
        ear: DVec3,
        yaw: f32,
        cabin: bool,
        mut cover: impl FnMut(DVec3, DVec3) -> f32,
    ) -> Vec<Voice> {
        if !ear.is_finite() || !yaw.is_finite() || !now.is_finite() {
            return Vec::new();
        }
        if let Some((prev, t)) = self.ear {
            let dt = now - t;
            if dt > 0. && dt <= 0.25 && ear.distance(prev) < (dt * 90.).max(1.0) {
                let v = ((ear - prev) / dt).clamp_length_max(90.);
                self.velocity = self.velocity.lerp(v, 1. - (-dt / 0.075).exp());
            } else {
                self.velocity = DVec3::ZERO;
            }
        }
        self.ear = Some((ear, now));
        let mut voices = Vec::new();
        self.sources.retain(|_, s| {
            let mem = memory_for(&s.spec);
            s.history
                .frames
                .back()
                .is_some_and(|p| now - p.time <= mem)
        });
        for (&id, s) in &mut self.sources {
            let Some(frame) = s.history.arrive(now, ear) else {
                continue;
            };
            let (max_r, ref_d, air_r) = acoustic_profile(&s.spec);
            let offset = frame.pos - ear;
            let distance = offset.length();
            if distance >= max_r || frame.rpm <= 0. {
                continue;
            }
            let (level, rate) = super::rotor_mix(&s.spec, frame.rpm);
            if now >= s.next_trace {
                s.cover = cover(ear, frame.pos);
                s.next_trace = now + 0.045 + f64::from(id % 11) * 0.001;
            }
            let p = path_with_profile(distance as f32, s.cover, cabin, max_r as f32, ref_d, air_r);
            let spec_boost = if s.spec == "shahed_136" { 2.25 } else { 1.52 };
            let gain = level * spec_boost * p.gain;
            if gain > 0.0011 {
                voices.push(Voice {
                    id,
                    clip: super::rotor_clip(&s.spec),
                    gain,
                    pan: pan(offset, yaw),
                    pitch: rate * shift(offset, frame.vel, self.velocity),
                    cutoff: p.cutoff,
                    delay: (now - frame.time) as f32,
                    cover: s.cover,
                });
            }
        }
        voices.sort_unstable_by(|a, b| b.gain.total_cmp(&a.gain).then(a.id.cmp(&b.id)));
        voices.truncate(6);
        voices
    }
}

// One independently filtered track per audible source. Keep a stopped track
// alive just long enough for the final volume ramp, including voice stealing.
pub(super) struct Channel {
    pub clip: &'static str,
    _track: TrackHandle,
    sound: StaticSoundHandle,
    filter: FilterHandle,
}
impl Channel {
    pub fn start<B: Backend>(
        manager: &mut AudioManager<B>,
        data: &StaticSoundData,
        v: Voice,
        room: Option<&super::environment::Bus>,
    ) -> Result<Self, String> {
        let mut builder = TrackBuilder::new().persist_until_sounds_finish(true);
        if let Some(room) = room {
            builder = room.route(builder, true);
        }
        let filter = builder.add_effect(FilterBuilder::new().cutoff(v.cutoff));
        let mut track = manager.add_sub_track(builder).map_err(|e| e.to_string())?;
        // Offsets keep equal audio loops on neighbouring objects out of phase.
        let phase = f64::from(v.id.wrapping_mul(2654435761)) / f64::from(u32::MAX);
        let sound = track
            .play(
                data.loop_region(..)
                    .start_position(phase * data.duration().as_secs_f64() * 0.99)
                    .volume(Decibels(-60.))
                    .playback_rate(safe_playback_rate(v.pitch))
                    .panning(Panning(v.pan)),
            )
            .map_err(|e| e.to_string())?;
        Ok(Self {
            clip: v.clip,
            _track: track,
            sound,
            filter,
        })
    }
    pub fn apply(&mut self, v: Voice) {
        let t = Tween {
            duration: std::time::Duration::from_millis(45),
            ..Default::default()
        };
        self.sound
            .set_volume(Decibels(linear_gain_to_db(v.gain)), t);
        self.sound.set_playback_rate(safe_playback_rate(v.pitch), t);
        self.sound.set_panning(Panning(v.pan), t);
        self.filter.set_cutoff(v.cutoff, t);
    }
}
impl Drop for Channel {
    fn drop(&mut self) {
        self.sound.stop(Tween {
            duration: std::time::Duration::from_millis(40),
            ..Default::default()
        });
    }
}

#[cfg(test)]
pub(super) mod capture;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn arrival_uses_the_emission_position_and_keeps_the_last_sound_in_flight() {
        let mut history = History::default();
        for i in 0..=20 {
            let time = f64::from(i) * 0.01;
            history.push(time, DVec3::X * (68.6 - 20. * time), -DVec3::X * 20., 6000.);
        }
        assert!(history.arrive(0.18, DVec3::ZERO).is_none());
        let sound = history.arrive(0.20, DVec3::ZERO).unwrap();
        assert!((sound.pos.x - 68.6).abs() < 0.02);
        assert!(history.arrive(0.34, DVec3::ZERO).is_some());
        assert!(history.arrive(0.46, DVec3::ZERO).is_none());
    }
    #[test]
    fn radial_motion_changes_pitch_without_changing_motor_speed() {
        let p = DVec3::Z * 40.;
        let v = DVec3::Z * 28.;
        assert!(shift(p, -v, DVec3::ZERO) > 1.08);
        assert!(shift(p, v, DVec3::ZERO) < 0.93);
        assert_eq!(shift(p, DVec3::X * 28., DVec3::ZERO), 1.);
        assert_eq!(shift(p, v, v), 1.);
        assert!(shift(p, DVec3::ZERO, v) > 1.07);
        assert_eq!(shift(DVec3::ZERO, v, v), 1.);
    }
    #[test]
    fn air_cabin_and_geometry_dull_the_sound_and_reduce_its_level() {
        let p = DVec3::new(0.5, 0.5, 0.5);
        let q = p + DVec3::X * 24.;
        let wall = |v: glam::IVec3| if v.x == 7 { 1. } else { 0. };
        let blocked = trace(p, q, wall);
        assert!((blocked - 1.).abs() < 1e-4);
        assert!((trace(q, p, wall) - blocked).abs() < 1e-4);
        assert_eq!(trace(p, p + DVec3::Y * 2., wall), 0.);
        assert!(trace(p, p + DVec3::new(12., 8., 1.), wall) > 0.9);
        let plain = path(24., 0., false);
        for m in [
            path(135., 0., false),
            path(24., blocked, false),
            path(24., 0., true),
        ] {
            assert!(m.gain < plain.gain && m.cutoff < plain.cutoff);
        }
        assert!(path(24., 2., false).gain < path(24., 1., false).gain);
        assert!(path(24., blocked, false).gain > 0.);
    }
    #[test]
    fn shahed_and_lancet_propagate_at_long_range_with_retarded_time_and_doppler() {
        assert!(max_range("shahed_136") >= 1000.0);
        assert!(max_range("lancet_3") >= 500.0);
        let mem = memory_for("shahed_136");
        let mut history = History::default();
        // Shahed flying toward ear from 600 m at 50 m/s: retarded sound arrives at t ≈ 600 / 343 ≈ 1.75 s.
        for i in 0..=40 {
            let t = f64::from(i) * 0.05;
            history.push_with_memory(
                t,
                DVec3::new(600.0 - 50.0 * t, 90.0, 0.0),
                DVec3::new(-50.0, 0.0, 0.0),
                4200.0,
                mem,
            );
        }
        assert!(history.arrive(1.20, DVec3::ZERO).is_none());
        let arrived = history
            .arrive(1.90, DVec3::ZERO)
            .expect("Shahed retarded wave must arrive after ~1.77 s");
        assert!(arrived.pos.x > 580.0);
        // Approaching Shahed shifts pitch up; receding shifts pitch down.
        let approaching = shift(arrived.pos, arrived.vel, DVec3::ZERO);
        let receding = shift(arrived.pos, -arrived.vel, DVec3::ZERO);
        assert!(approaching > 1.12 && receding < 0.90);
        // Long-range air absorption keeps Shahed audible at 600 m while rolling off highs smoothly.
        let (max_r, ref_d, abs_ref) = acoustic_profile("shahed_136");
        let far = path_with_profile(600.0, 0.0, false, max_r as f32, ref_d, abs_ref);
        let near = path_with_profile(80.0, 0.0, false, max_r as f32, ref_d, abs_ref);
        assert!(far.gain > 0.03 && far.gain < near.gain && far.cutoff < near.cutoff);
    }
}
