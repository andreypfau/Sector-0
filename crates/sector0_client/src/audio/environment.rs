//! Listener-side acoustics for spatial recordings.

use super::propagation;
use crate::tactical::physics::SPEED_OF_SOUND_MPS;
use glam::{DVec3, IVec3};
use kira::{
    AudioManager, Decibels, Frame, Mix, Panning, Tween,
    backend::Backend,
    command::{CommandReader, CommandWriter, command_writer_and_reader},
    effect::{
        Effect, EffectBuilder,
        reverb::{ReverbBuilder, ReverbHandle},
    },
    info::Info,
    track::{SendTrackBuilder, SendTrackHandle, TrackBuilder, TrackHandle},
};
use mcrs_minecraft_client_world::column_change::ColumnChange;
use std::time::{Duration, Instant};

const TAP_LIMIT: usize = 3;
const RADIUS: f64 = 24.;
/// Base room reflection/reverb send level for 1P weapon handling foley (`-9 dB` ≈ `0.355` linear).
pub(super) const WEAPON_FOLEY_SEND_DB: f32 = -9.0;
const WEAPON_FOLEY_SEND_GAIN: f32 = 0.354_813_4; // 10^(-9 / 20)

/// Computes the linear send gain into the room reflections bus for 1P weapon handling foley:
/// `-9 dB` (`~0.355`) at full enclosure (`1.0`), smoothly scaled by enclosure, and strictly `0.0` outdoors.
#[must_use]
pub(super) fn weapon_foley_reverb_send_gain(enclosure_01: f32) -> f32 {
    if !enclosure_01.is_finite() || enclosure_01 <= 0.0 {
        return 0.0;
    }
    WEAPON_FOLEY_SEND_GAIN * enclosure_01.clamp(0.0, 1.0)
}

#[must_use]
fn weapon_foley_reverb_send_db(enclosure_01: f32) -> Decibels {
    let gain = weapon_foley_reverb_send_gain(enclosure_01);
    if gain <= 0.0005 {
        Decibels::SILENCE
    } else {
        Decibels(super::linear_gain_to_db(gain).min(WEAPON_FOLEY_SEND_DB))
    }
}

/// Returns `true` for 1P weapon handling foley under `weapon/` (reloads, bolt/slide clacks,
/// dry fire, draw/put-away, mag checks, barrel bumps, mount touches, selector/tactical switches)
/// while keeping UI/inventory clicks, head-mounted electronics, gunshots, tails, and impacts dry.
#[must_use]
pub(super) fn is_weapon_handling_foley(path: &str) -> bool {
    let p = path.trim_start_matches(['/', '\\']);
    let Some(rest) = p.strip_prefix("weapon/") else {
        return false;
    };
    !(rest.starts_with("attach_")
        || rest.starts_with("nvg_")
        || rest.starts_with("impact_")
        || rest.starts_with("ricochet_")
        || rest.starts_with("bullet_")
        || rest.starts_with("shot_tail_")
        || rest.starts_with("casing_")
        || rest == "ammo_box_open.ogg"
        || rest == "head_pop.ogg"
        || rest.contains("_shot_")
        || rest.ends_with("/shot.ogg")
        || rest.contains("_silence_")
        || rest.contains("_sil_")
        || rest.contains("ui_")
        || rest.ends_with("_ui.ogg"))
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Reflection {
    direction: DVec3,
    delay: f32,
    pan: f32,
    gain: f32,
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Room {
    openness: f32,
    tail: f32,
    feedback: f32,
    taps: [Reflection; TAP_LIMIT],
}

fn reflectivity(block: &str) -> f32 {
    let has = |parts: &[&str]| parts.iter().any(|part| block.contains(part));
    if has(&[
        "wool", "leaves", "snow", "carpet", "moss", "hay", "grass", "dirt", "water",
    ]) {
        0.21
    } else if has(&["iron", "copper", "glass", "metal"]) {
        0.96
    } else if has(&["planks", "wood", "log", "bamboo", "door", "fence", "barrel"]) {
        0.57
    } else {
        0.82
    }
}

/// Diagonals and upward rays estimate enclosure. Only the four wall normals
/// create taps, so one continuous facade doesn't echo three times.
fn probe<'a>(ear: DVec3, yaw: f32, mut material: impl FnMut(IVec3) -> Option<&'a str>) -> Room {
    let mut room = Room {
        openness: 1.,
        ..Default::default()
    };
    if !ear.is_finite() || !yaw.is_finite() {
        return room;
    }
    let mut hits = 0_f32;
    let mut span = 0.;
    let mut hardness = 0.;
    let mut walls = [Reflection::default(); 4];
    let sides = [DVec3::X, DVec3::NEG_X, DVec3::Z, DVec3::NEG_Z];
    let directions = sides
        .into_iter()
        .chain(sides.map(|n| (n + n.cross(DVec3::Y)).normalize()))
        .chain(sides.map(|n| (n + DVec3::Y).normalize()))
        .chain([DVec3::Y]);
    for (i, direction) in directions.enumerate() {
        propagation::walk(ear, ear + direction * RADIUS, |cell, distance, width| {
            if width < 0.05 {
                return false;
            }
            let Some(name) = material(cell) else {
                return false;
            };
            let reflect = reflectivity(name);
            hits += 1.;
            span += distance;
            hardness += reflect;
            if let Some(wall) = walls.get_mut(i) {
                // Thin poles and isolated blocks make poor reflectors.
                let area =
                    if material(cell + IVec3::Y).is_some() || material(cell - IVec3::Y).is_some() {
                        1.
                    } else {
                        0.25
                    };
                *wall = Reflection {
                    direction,
                    pan: propagation::pan(direction, yaw),
                    delay: (2. * distance / SPEED_OF_SOUND_MPS).max(0.004),
                    gain: 0.21 * reflect * area / (1. + 0.085 * distance),
                };
            }
            true
        });
    }
    if hits == 0. {
        return room;
    }
    let enclosure = hits / 13.;
    let surface = hardness / hits;
    let size = (span / hits / 16.).clamp(0., 1.);
    room.openness = 1. - enclosure;
    room.tail = 0.48 * enclosure.powi(2) * surface;
    room.feedback = 0.38 + 0.26 * surface + 0.22 * size;
    walls.sort_unstable_by(|a, b| b.gain.total_cmp(&a.gain));
    for mut wall in walls
        .into_iter()
        .take(TAP_LIMIT)
        .filter(|tap| tap.gain > 0.)
    {
        // Avoid coincident returns between parallel walls. Never modulate the
        // delay line in flight: movement crossfades between fixed paths.
        while room
            .taps
            .iter()
            .any(|tap| (tap.delay - wall.delay).abs() < 0.003)
        {
            wall.delay += 0.004;
        }
        wall.gain *= 1. - enclosure * 0.32;
        if let Some(slot) = room.taps.iter_mut().find(|tap| tap.gain == 0.) {
            *slot = wall;
        }
    }
    room
}

#[derive(Default)]
struct Cache {
    sampled: Option<(DVec3, f64)>,
    dirty: bool,
    room: Room,
}

impl Cache {
    fn invalidate(&mut self, change: &ColumnChange) {
        if let Some((ear, _)) = self.sampled {
            self.dirty |= match change {
                ColumnChange::Reblocked(p, _) => {
                    let cell = IVec3::new(p.x, p.y, p.z).as_dvec3();
                    (cell - ear).abs().max_element() <= RADIUS + 1.
                }
                ColumnChange::Arrived(p, _) | ColumnChange::Departed(p, _) => {
                    (f64::from(p.x) * 16. + 8. - ear.x).abs() <= RADIUS + 8.
                        && (f64::from(p.z) * 16. + 8. - ear.z).abs() <= RADIUS + 8.
                }
                _ => false,
            };
        }
    }

    fn sample<'a>(
        &mut self,
        now: f64,
        ear: DVec3,
        yaw: f32,
        material: impl FnMut(IVec3) -> Option<&'a str>,
    ) -> Room {
        if !now.is_finite() || !yaw.is_finite() || !ear.is_finite() {
            *self = Self::default();
            return Room {
                openness: 1.,
                ..Default::default()
            };
        }
        if self.sampled.is_none_or(|(last, time)| {
            let age = now - time;
            !(0.0..0.5).contains(&age)
                // An ear can clear a doorway or a low wall in less than 40 cm.
                || (age >= 0.06
                    && (self.dirty
                        || last.floor() != ear.floor()
                        || last.distance_squared(ear) > 0.16))
        }) {
            self.room = probe(ear, yaw, material);
            self.sampled = Some((ear, now));
            self.dirty = false;
        }
        // Turning the listener is independent of the world probe frequency.
        let mut room = self.room;
        for tap in &mut room.taps {
            tap.pan = propagation::pan(tap.direction, yaw);
        }
        room
    }
}

/// One persistent wet-only send for the entire scene. Its input has already
/// passed through the source's travel delay, Doppler, panning and obstruction.
pub(super) struct Bus {
    track: SendTrackHandle,
    movement: TrackHandle,
    weapon_foley: TrackHandle,
    writer: CommandWriter<Room>,
    time: CommandReader<f32>,
    last_us: f32,
    cache: Cache,
    current: Option<Room>,
    reverb: ReverbHandle,
}

impl Bus {
    pub fn install<B: Backend>(manager: &mut AudioManager<B>) -> Result<Self, String> {
        let (writer, reader) = command_writer_and_reader();
        let (report, time) = command_writer_and_reader();
        let (tail, reverb) = ReverbBuilder::new()
            .mix(Mix::WET)
            .feedback(0.55)
            .damping(0.42)
            .build();
        let effect = Response {
            reader,
            report,
            tail,
            old: Taps::default(),
            next: Taps::default(),
            fade: 1.,
            rate: 0.,
            line: Vec::new(),
            cursor: 0,
            low: 0.,
            early: Vec::new(),
            elapsed: Duration::ZERO,
            frames: 0,
        };
        let builder = SendTrackBuilder::new().with_built_effect(Box::new(effect));
        let track = manager.add_send_track(builder).map_err(|e| e.to_string())?;
        let movement = manager
            .add_sub_track(TrackBuilder::new().with_send(&track, Decibels(-5.)))
            .map_err(|e| e.to_string())?;
        let weapon_foley = manager
            .add_sub_track(TrackBuilder::new().with_send(&track, Decibels::SILENCE))
            .map_err(|e| e.to_string())?;
        Ok(Self {
            track,
            movement,
            weapon_foley,
            writer,
            time,
            last_us: 0.,
            cache: Cache::default(),
            current: None,
            reverb,
        })
    }

    fn profile(&mut self, room: Room) {
        if self.current == Some(room) {
            return;
        }
        // Keep the existing decay when turning or leaving the room.
        if room.tail > 0. && self.current.is_none_or(|old| old.feedback != room.feedback) {
            self.reverb.set_feedback(
                f64::from(room.feedback),
                Tween {
                    duration: Duration::from_millis(150),
                    ..Default::default()
                },
            );
        }
        if self
            .current
            .is_none_or(|old| (old.openness - room.openness).abs() > 1e-4)
        {
            let enclosure = (1.0 - room.openness).clamp(0.0, 1.0);
            let _ = self.weapon_foley.set_send(
                self.track.id(),
                weapon_foley_reverb_send_db(enclosure),
                Tween {
                    duration: Duration::from_millis(75),
                    ..Default::default()
                },
            );
        }
        self.current = Some(room);
        self.writer.write(room);
    }

    pub fn listen(
        &mut self,
        now: f64,
        listener: Option<(DVec3, f32)>,
        terrain: propagation::Terrain<'_>,
        changes: &mut bevy::prelude::MessageReader<ColumnChange>,
        metrics: &mut super::AudioMetrics,
    ) {
        for change in changes.read() {
            self.cache.invalidate(change);
        }
        let room = if let Some((ear, yaw)) = listener {
            self.cache
                .sample(now, ear, yaw, |cell| terrain.surface(cell).map(|s| s.0))
        } else {
            self.cache = Cache::default();
            Room {
                openness: 1.,
                ..Default::default()
            }
        };
        self.profile(room);
        metrics.room_openness = room.openness;
        metrics.room_reflections = room.taps.iter().filter(|tap| tap.gain > 0.).count();
        metrics.room_tail = room.tail;
        metrics.room_dsp_us = self.dsp_us();
    }

    pub fn route(&self, builder: TrackBuilder, continuous: bool) -> TrackBuilder {
        // Sustained propulsion gets a much lower send than transients or voices.
        builder.with_send(&self.track, Decibels(if continuous { -17. } else { -3. }))
    }

    pub fn local_contact(&mut self, path: &str) -> Option<&mut TrackHandle> {
        // Explicit allowlist: status feedback, UI and headset audio stay dry.
        if path == "player/prone_drop.ogg"
            || path.starts_with("player/crawl_")
            || path.starts_with("player/mantle_grab_")
            || path.starts_with("player/land_heavy_")
        {
            Some(&mut self.movement)
        } else if is_weapon_handling_foley(path) {
            Some(&mut self.weapon_foley)
        } else {
            None
        }
    }

    fn dsp_us(&mut self) -> f32 {
        if let Some(us) = self.time.read() {
            self.last_us = us;
        }
        self.last_us
    }
}

#[derive(Default, Clone, Copy)]
struct Taps {
    paths: [(usize, Frame); TAP_LIMIT],
    tail: f32,
}

impl Taps {
    fn new(room: Room, rate: f32) -> Self {
        Self {
            paths: room.taps.map(|tap| {
                let stereo = Frame::from_mono(tap.gain).panned(Panning(tap.pan));
                ((rate * tap.delay).round() as usize, stereo)
            }),
            tail: room.tail,
        }
    }

    fn scatter(&self, level: f32, line: &mut [Frame], cursor: usize) {
        if level == 0. || line.is_empty() {
            return;
        }
        for (delay, stereo) in self.paths {
            if delay > 0
                && let Some(sample) = line.get_mut((cursor + delay) % line.len())
            {
                *sample += stereo * level;
            }
        }
    }
}

/// All scratch buffers are allocated at initialization. The audio thread only
/// reads the latest room, never world geometry, locks or decoded assets.
struct Response {
    reader: CommandReader<Room>,
    report: CommandWriter<f32>,
    tail: Box<dyn Effect>,
    old: Taps,
    next: Taps,
    fade: f32,
    rate: f32,
    line: Vec<Frame>,
    cursor: usize,
    low: f32,
    early: Vec<Frame>,
    elapsed: Duration,
    frames: usize,
}

impl Response {
    fn reset(&mut self, sample_rate: u32) {
        let rate = sample_rate.clamp(8000, 384000) as f32;
        if self.rate > 0. {
            for (delay, _) in &mut self.next.paths {
                *delay = (*delay as f32 * rate / self.rate).round() as usize;
            }
        }
        self.rate = rate;
        self.line = vec![Frame::ZERO; (rate * 0.16) as usize];
        self.cursor = 0;
        self.low = 0.;
        self.old = self.next;
        self.fade = 1.;
        self.elapsed = Duration::ZERO;
        self.frames = 0;
    }
}

impl Effect for Response {
    fn init(&mut self, sample_rate: u32, buffer_size: usize) {
        self.reset(sample_rate);
        self.early = vec![Frame::ZERO; buffer_size];
        self.tail.init(self.rate as u32, buffer_size);
    }

    fn on_change_sample_rate(&mut self, sample_rate: u32) {
        self.reset(sample_rate);
        self.tail.on_change_sample_rate(self.rate as u32);
    }

    fn on_start_processing(&mut self) {
        self.tail.on_start_processing();
        if self.fade >= 1.
            && let Some(room) = self.reader.read()
        {
            self.old = self.next;
            self.next = Taps::new(room, self.rate);
            self.fade = 0.;
        }
    }

    fn process(&mut self, input: &mut [Frame], dt: f64, info: &Info) {
        let start = Instant::now();
        let step = (dt / 0.075) as f32;
        let low_pass = 1. - (-2. * std::f32::consts::PI * 5200. * dt as f32).exp();
        for (dry, early) in input.iter_mut().zip(&mut self.early) {
            if !dry.left.is_finite() {
                dry.left = 0.0;
            }
            if !dry.right.is_finite() {
                dry.right = 0.0;
            }
            let mono = (dry.left + dry.right) * 0.5;
            if !self.low.is_finite() {
                self.low = 0.0;
            }
            self.low += (mono - self.low) * low_pass;
            self.fade = (self.fade + step).min(1.);
            // Schedule returns into the future. Changing the room must never
            // replay dry history, bend pitch or cancel an in-flight reflection.
            if self.fade < 1. {
                self.old
                    .scatter(self.low * (1. - self.fade), &mut self.line, self.cursor);
            }
            self.next
                .scatter(self.low * self.fade, &mut self.line, self.cursor);
            *dry *= self.old.tail * (1. - self.fade) + self.next.tail * self.fade;
            if let Some(sample) = self.line.get_mut(self.cursor) {
                *early = std::mem::take(sample);
                if !early.left.is_finite() {
                    early.left = 0.0;
                }
                if !early.right.is_finite() {
                    early.right = 0.0;
                }
                self.cursor = (self.cursor + 1) % self.line.len();
            }
        }
        // Fade the excitation, never the existing tail.
        self.tail.process(input, dt, info);
        for (frame, early) in input.iter_mut().zip(&self.early) {
            *frame += *early;
            if !frame.left.is_finite() {
                frame.left = 0.0;
            }
            if !frame.right.is_finite() {
                frame.right = 0.0;
            }
        }
        self.elapsed += start.elapsed();
        self.frames += input.len();
        if self.frames >= (self.rate * 0.1) as usize {
            self.report
                .write(self.elapsed.as_secs_f32() * 10000. * self.rate / self.frames as f32);
            self.frames = 0;
            self.elapsed = Duration::ZERO;
        }
    }
}

#[cfg(test)]
mod passage;

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::propagation::capture::Capture;
    use super::{Bus, Cache, ColumnChange, DVec3, IVec3, Room, TrackBuilder, probe};
    use mcrs_voxel::{BlockPos, BlockStateId};
    use sector0_protocol::messages::{GrenadeEventMsg, PlayerVocalEventMsg};

    const EAR: DVec3 = DVec3::new(0.5, 1.5, 0.5);

    fn enclosed(size: i32, material: &'static str) -> Room {
        probe(EAR, 0., |p| {
            (p.x.abs() >= size || p.z.abs() >= size || p.y >= size + 1 || p.y < 0)
                .then_some(material)
        })
    }

    #[test]
    fn open_ground_is_dry_and_a_single_facade_changes_ears_with_yaw() {
        let field = probe(EAR, 0., |p| (p.y < 0).then_some("grass_block"));
        assert_eq!(field.openness, 1.);
        assert_eq!(field.tail, 0.);
        assert!(field.taps.iter().all(|tap| tap.gain == 0.));
        let facade = |p: IVec3| (p.x == 5).then_some("stone");
        let left = probe(EAR, 0., facade);
        let right = probe(EAR, 180., facade);
        assert_eq!(left.taps.iter().filter(|tap| tap.gain > 0.).count(), 1);
        assert!(left.taps[0].pan < -0.75 && right.taps[0].pan > 0.75);
        assert!((0.024..0.029).contains(&left.taps[0].delay));
        assert!(left.tail < 0.04);
    }

    #[test]
    fn alley_has_distinct_returns_and_larger_hard_rooms_decay_slower() {
        let alley = probe(EAR, 0., |p| (p.x == -4 || p.x == 8).then_some("stone"));
        let taps = alley.taps;
        assert!(taps[0].gain > taps[1].gain && taps[1].gain > 0.);
        assert!(taps[0].pan * taps[1].pan < 0.);
        assert!(taps[0].delay + 0.01 < taps[1].delay);
        let small = enclosed(3, "stone");
        let soft = enclosed(3, "white_wool");
        let hangar = enclosed(15, "iron_block");
        assert!(
            small.taps.iter().enumerate().all(|(i, a)| {
                small.taps[..i]
                    .iter()
                    .all(|b| (a.delay - b.delay).abs() >= 0.003)
            }),
            "equal-length wall returns should not stack"
        );
        assert!(small.openness < alley.openness && small.tail > alley.tail);
        assert!(small.tail > soft.tail && small.taps[0].gain > soft.taps[0].gain);
        assert!(hangar.feedback > small.feedback && hangar.feedback < 1.);
        assert!(small.taps.iter().map(|t| t.gain).sum::<f32>() < 0.45);
    }

    #[test]
    fn short_step_past_a_door_jamb_refreshes_the_probe_after_the_budget_interval() {
        let mut cache = Cache::default();
        let jamb = |p: IVec3| (p.x == 3 && p.z == 0).then_some("stone");
        let outside = DVec3::new(0.5, 1.5, 0.96);
        let inside = DVec3::new(0.5, 1.5, 1.04);
        let closed = cache.sample(0., outside, 0., jamb);
        assert!(closed.taps[0].gain > 0.);
        cache.sample(0.02, inside, 0., |_| panic!("probe exceeded budget"));
        let clear = cache.sample(0.07, inside, 0., jamb);
        assert_eq!(clear.taps[0].gain, 0.);
    }

    #[test]
    fn door_and_demolition_invalidate_local_probes_but_turns_and_far_changes_do_not() {
        let mut cache = Cache::default();
        let closed = cache.sample(0., EAR, 0., |p| (p.x == 3).then_some("oak_door"));
        let change = |x| ColumnChange::Reblocked(BlockPos::new(x, 1, 0), BlockStateId::AIR);
        cache.invalidate(&change(100));
        let turned = cache.sample(0.10, EAR, 180., |_| panic!("unexpected world read"));
        assert!(turned.taps[0].pan * closed.taps[0].pan < 0.);
        cache.invalidate(&change(3));
        let open = cache.sample(0.11, EAR, 180., |_| None);
        assert!(open.openness > closed.openness && open.taps[0].gain == 0.);
        let upstairs = cache.sample(0.2, EAR + DVec3::Y * 4., 180., |p| {
            (p.y >= 7 || (p.y >= 4 && p.x.abs() >= 3)).then_some("stone")
        });
        assert!(upstairs.tail > open.tail);
        assert_eq!(cache.sample(0.3, DVec3::NAN, 0., |_| None).tail, 0.);
    }

    fn render(
        clip: &str,
        room: Option<Room>,
        continuous: bool,
        changes: &[(usize, Room)],
    ) -> (Vec<f32>, f32) {
        let db = if changes.is_empty() { 0. } else { -9. };
        render_at_level(clip, room, continuous, changes, db)
    }

    fn render_at_level(
        clip: &str,
        room: Option<Room>,
        continuous: bool,
        changes: &[(usize, Room)],
        db: f32,
    ) -> (Vec<f32>, f32) {
        let mut manager = AudioManager::<Capture>::new(AudioManagerSettings::default()).unwrap();
        let mut bus = Bus::install(&mut manager).unwrap();
        let mut builder = TrackBuilder::new()
            .persist_until_sounds_finish(true)
            .sound_capacity(1)
            .sub_track_capacity(1);
        if let Some(profile) = room {
            bus.profile(profile);
            builder = bus.route(builder, continuous);
        }
        let local = room.is_some() && bus.local_contact(clip).is_some();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../client/src/main/resources/assets/sector0/sounds")
            .join(clip);
        let mut data = StaticSoundData::from_file(path)
            .unwrap()
            .volume(Decibels(db));
        if !changes.is_empty() {
            data = data.loop_region(..);
        }
        let end = (data.duration().as_secs_f64() * 96000.).ceil() as usize;
        // A stationary listener already has a settled room before the contact.
        let renderer = manager.backend_mut().0.as_mut().unwrap();
        for _ in 0..16 {
            renderer.on_start_processing();
            renderer.process(&mut [0.; 960], 2);
        }
        if local {
            bus.local_contact(clip).unwrap().play(data).unwrap();
        } else {
            manager.add_sub_track(builder).unwrap().play(data).unwrap();
        }
        let renderer = manager.backend_mut().0.as_mut().unwrap();
        let mut samples = Vec::new();
        let mut peak_us = 0_f32;
        let stop = changes
            .last()
            .map_or(end + 96000, |(last, _)| 96 * (last + 2000));
        while samples.len() < stop {
            let ms = samples.len() / 96;
            for &(at, next) in changes {
                if ms == at {
                    bus.profile(next);
                }
            }
            renderer.on_start_processing();
            let mut out = [0.; 960];
            renderer.process(&mut out, 2);
            if samples.len() < end || !changes.is_empty() {
                peak_us = peak_us.max(bus.dsp_us());
            }
            samples.extend(out);
        }
        assert!(samples.iter().all(|v| v.is_finite() && v.abs() < 1.));
        if room.is_some_and(|p| p.tail > 0.1) && changes.is_empty() {
            assert!(samples[end + 2000..].iter().any(|v| v.abs() > 0.000001));
        }
        (samples, peak_us)
    }

    #[test]
    fn compare_recorded_world_sources_in_field_at_wall_and_indoors() {
        let field = probe(EAR, 0., |_| None);
        let wall = probe(EAR, 0., |p| (p.x == 5).then_some("stone"));
        let house = enclosed(3, "stone");
        let environments = [("field", field), ("wall", wall), ("house", house)];
        for (name, clip, gain) in [
            ("step", "player/steps/stone_2.ogg", 0.49),
            ("drop", "grenade/bounce.ogg", OBJECT_CONTACT_GAIN),
            ("npc", "player/voice/exertion_breath_1.ogg", 0.66),
            ("flyby", "", 1.),
        ] {
            let play = |room| {
                if name == "flyby" {
                    propagation::capture::passage("mavic_3t", 6600., true, |bus| bus.profile(room))
                } else {
                    render_at_level(clip, Some(room), false, &[], linear_gain_to_db(gain)).0
                }
            };
            let mut reference = Vec::new();
            for (scene, profile) in environments {
                let pcm = play(profile);
                if reference.is_empty() {
                    reference = pcm.clone();
                } else {
                    let onset = |samples: &[f32]| samples.iter().position(|v| v.abs() > 0.000001);
                    assert_eq!(onset(&pcm), onset(&reference));
                    assert!(
                        pcm.iter()
                            .zip(&reference)
                            .any(|(a, b)| (a - b).abs() > 0.00001)
                    );
                }
                if let Some(dir) = std::env::var_os("SECTOR0_QA_AUDIO_DIR") {
                    let file =
                        std::path::Path::new(&dir).join(format!("compare_{name}_{scene}.f32le"));
                    std::fs::write(
                        file,
                        pcm.into_iter()
                            .flat_map(f32::to_le_bytes)
                            .collect::<Vec<_>>(),
                    )
                    .unwrap();
                }
            }
        }
    }

    #[test]
    fn recorded_contact_keeps_the_direct_onset_and_leaves_a_bounded_stereo_tail() {
        let clip = "player/feedback/fall_stone.ogg";
        let (direct, _) = render(clip, None, false, &[]);
        let (field, _) = render(clip, Some(probe(EAR, 0., |_| None)), false, &[]);
        assert!(direct == field);
        let hall = enclosed(12, "stone");
        let (wet, us) = render(clip, Some(hall), false, &[]);
        let (hum, _) = render(clip, Some(hall), true, &[]);
        let energy = |data: &[f32]| {
            data.iter()
                .zip(&direct)
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f32>()
        };
        assert_eq!(wet[..2000], direct[..2000]);
        assert!(energy(&wet) > 5. * energy(&hum) && energy(&hum) > 0.);
        assert!(us > 0. && us.is_finite());
        eprintln!("contact, peak 100-ms window, room DSP per 10 ms: {us:.2} us");

        if let Some(dir) = std::env::var_os("SECTOR0_QA_AUDIO_DIR") {
            let save = |name: &str, samples: &[f32]| {
                let bytes = samples
                    .iter()
                    .flat_map(|s| s.to_le_bytes())
                    .collect::<Vec<_>>();
                std::fs::write(
                    std::path::Path::new(&dir).join(format!("{name}.f32le")),
                    bytes,
                )
                .unwrap();
            };
            let open = probe(EAR, 0., |_| None);
            let facade = |yaw| probe(EAR, yaw, |p| (p.x == 5).then_some("stone"));
            let room = enclosed(3, "stone");
            save("field", &field);
            save("facade", &render(clip, Some(facade(0.)), false, &[]).0);
            save("room", &render(clip, Some(room), false, &[]).0);
            save("hangar", &wet);
            let changes = [
                (1000, facade(0.)),
                (2500, facade(180.)),
                (4000, room),
                (6000, open),
            ];
            let motor = rotor_clip("mavic_3t");
            save("doorway", &render(motor, Some(open), true, &changes).0);
            save("doorway_dry", &render(motor, None, true, &changes).0);
        }
    }

    #[test]
    fn recorded_grab_has_a_side_return_in_an_alley_and_a_longer_tail_in_a_hall() {
        let clip = "player/mantle_grab_1.ogg";
        let (dry, _) = render(clip, None, false, &[]);
        let capture = |name: &str, profile: Room| {
            let (mix, _) = render(clip, Some(profile), false, &[]);
            if let Some(dir) = std::env::var_os("SECTOR0_QA_AUDIO_DIR") {
                std::fs::write(
                    std::path::Path::new(&dir).join(format!("grab_{name}.f32le")),
                    mix.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>(),
                )
                .unwrap();
            }
            mix.iter().zip(&dry).map(|(a, b)| a - b).collect::<Vec<_>>()
        };
        let field = capture("field", probe(EAR, 0., |_| None));
        assert!(field.iter().all(|&x| x == 0.));
        let side = capture("wall", probe(EAR, 0., |p| (p.x == -4).then_some("stone")));
        let alley = capture(
            "alley",
            probe(EAR, 0., |p| (p.x == -4 || p.x == 8).then_some("stone")),
        );
        let energy = |pcm: &[f32], ear| pcm.iter().skip(ear).step_by(2).map(|s| s * s).sum::<f32>();
        assert!(energy(&side, 1) > 3. * energy(&side, 0));
        assert!(energy(&alley, 0) > 3. * energy(&side, 0));
        let small = capture("room", enclosed(3, "stone"));
        let hall = capture("hangar", enclosed(12, "stone"));
        // The last second is mixer decay after the recorded clip has ended.
        let late = |mix: &[f32]| mix.iter().rev().take(76_800).map(|s| s * s).sum::<f32>();
        assert!(late(&small) > 0. && late(&hall) > 2. * late(&small));
    }

    #[test]
    fn doorway_crossfade_preserves_the_loop_and_yaw_swaps_the_reflected_energy() {
        let clip = rotor_clip("mavic_3t");
        let field = probe(EAR, 0., |_| None);
        let facade = |p: IVec3| (p.x == 4).then_some("stone");
        let changes = [
            (200, probe(EAR, 0., facade)),
            (600, probe(EAR, 180., facade)),
            (1000, enclosed(4, "stone")),
            (1400, field),
        ];
        let (dry, _) = render(clip, None, true, &changes);
        let (mix, us) = render(clip, Some(field), true, &changes);
        let response: Vec<_> = mix.iter().zip(dry).map(|(a, b)| a - b).collect();
        let energy = |start: usize, end: usize, side| {
            response[96 * start..96 * end]
                .iter()
                .skip(side)
                .step_by(2)
                .map(|s| s * s)
                .sum::<f32>()
        };
        assert_eq!(energy(0, 219, 0), 0.);
        assert!(energy(340, 580, 0) > 3. * energy(340, 580, 1));
        assert!(energy(740, 980, 1) > 3. * energy(740, 980, 0));
        assert!(energy(1420, 1470, 0) > 0.);
        assert!(energy(1800, 2000, 0) < 0.001 * energy(1100, 1300, 0));
        eprintln!("moving loop, peak 100-ms window, room DSP per 10 ms: {us:.2} us");
    }

    #[test]
    fn only_world_contacts_use_the_extra_movement_track() {
        let mut manager = AudioManager::<Capture>::new(AudioManagerSettings::default()).unwrap();
        let mut bus = Bus::install(&mut manager).unwrap();
        for path in [
            "player/crawl_dirt_1.ogg",
            "player/prone_drop.ogg",
            "player/mantle_grab_1.ogg",
            "player/mantle_grab_2.ogg",
            "player/mantle_grab_3.ogg",
            "player/land_heavy_1.ogg",
        ] {
            assert!(bus.local_contact(path).is_some());
        }
        for path in [
            "med/voice/heartbeat_loop.ogg",
            "ui/spot_hit.ogg",
            "radio/button_press.ogg",
            "player/feedback/helmet_ring.ogg",
            "player/voice/exertion_breath_1.ogg",
            "player/climb_heave_1.ogg",
        ] {
            assert!(bus.local_contact(path).is_none());
        }
    }

    #[test]
    fn remote_voice_and_bounce_take_the_world_path_once_while_local_feedback_stays_dry() {
        let mut app = App::new();
        app.add_message::<Sector0ServerEvent>()
            .add_message::<PlaySoundRequest>()
            .add_message::<FallSound>()
            .init_resource::<Time>()
            .init_resource::<Sector0ClientWorldState>()
            .add_systems(Update, trigger_server_sounds);
        app.world_mut().spawn(JoinedGame {
            player_id: 7,
            dimensions: vec![],
        });
        for entity_id in [7, 9] {
            app.world_mut().write_message(Sector0ServerEvent {
                message: ServerMessage::PlayerVocalEvent(PlayerVocalEventMsg {
                    entity_id,
                    vocal_kind: VOCAL_JUMP_EFFORT,
                    intensity_q: 180,
                    pos: [10., 4., 1.],
                }),
            });
        }
        app.world_mut().write_message(Sector0ServerEvent {
            message: ServerMessage::GrenadeEvent(GrenadeEventMsg {
                grenade_entity_id: 45,
                thrower_entity_id: 7,
                grenade_id: String::new(),
                event_kind: 3,
                pos: [9., 3., 1.],
                vel: [0.; 3],
                normal: [0., 1., 0.],
                remaining_fuze_s: 0.,
            }),
        });
        app.update();
        let spatial: Vec<_> = app
            .world_mut()
            .resource_mut::<Messages<FallSound>>()
            .drain()
            .map(|s| (s.clip.into_owned(), s.pos.to_array()))
            .collect();
        assert_eq!(
            spatial,
            [
                ("player/voice/jump_effort_1.ogg".to_owned(), [10., 4., 1.]),
                ("grenade/bounce.ogg".to_owned(), [9., 3., 1.]),
            ]
        );
        let dry: Vec<_> = app
            .world_mut()
            .resource_mut::<Messages<PlaySoundRequest>>()
            .drain()
            .map(|s| s.relative_path)
            .collect();
        assert_eq!(dry, ["player/voice/jump_effort_1.ogg"]);
    }

    #[test]
    fn weapon_foley_reverb_send_scales_from_zero_outdoors_to_minus_9db_indoors() {
        use super::{
            WEAPON_FOLEY_SEND_DB, weapon_foley_reverb_send_db, weapon_foley_reverb_send_gain,
        };

        assert_eq!(weapon_foley_reverb_send_gain(0.0), 0.0);
        assert_eq!(weapon_foley_reverb_send_gain(-0.25), 0.0);
        assert_eq!(weapon_foley_reverb_send_gain(f32::NAN), 0.0);
        assert_eq!(weapon_foley_reverb_send_db(0.0), Decibels::SILENCE);

        let full = weapon_foley_reverb_send_gain(1.0);
        assert!((full - 0.3548).abs() < 0.001, "expected ~0.355 (-9 dB), got {full}");
        assert!(
            (weapon_foley_reverb_send_db(1.0).0 - WEAPON_FOLEY_SEND_DB).abs() < 0.05,
            "expected -9 dB at full enclosure"
        );
        assert_eq!(weapon_foley_reverb_send_gain(1.5), full);

        let half = weapon_foley_reverb_send_gain(0.5);
        assert!((half - full * 0.5).abs() < 1e-5);
        assert!(half > 0.0 && half < full);
    }

    #[test]
    fn weapon_handling_foley_routes_to_room_bus_indoors_and_stays_dry_outdoors_and_for_ui() {
        let mut manager = AudioManager::<Capture>::new(AudioManagerSettings::default()).unwrap();
        let mut bus = Bus::install(&mut manager).unwrap();
        for path in [
            "weapon/tarkov_mag_in_1.ogg",
            "weapon/tarkov_mag_out_1.ogg",
            "weapon/tarkov_ak_bolt_rack_1.ogg",
            "weapon/bolt_clack_1.ogg",
            "weapon/tarkov_dry_fire.ogg",
            "weapon/tarkov_mag_check.ogg",
            "weapon/tarkov_put_away_1.ogg",
            "weapon/barrel_bump.ogg",
            "weapon/rest_touch.ogg",
            "weapon/selector_click.ogg",
            "weapon/tarkov_art09/scar_mag_in.ogg",
            "weapon/tarkov_art09/ak74_mag_hit.ogg",
        ] {
            assert!(bus.local_contact(path).is_some(), "expected room send for {path}");
        }
        for path in [
            "weapon/attach_click.ogg",
            "weapon/attach_detach.ogg",
            "weapon/nvg_toggle_on.ogg",
            "weapon/ammo_box_open.ogg",
            "weapon/impact_flesh.ogg",
            "weapon/tarkov_ak_shot_1p_1.ogg",
            "weapon/tarkov_art09/shotgun_shot_1p_1.ogg",
            "weapon/tarkov_art09/m3_sil_1p.ogg",
            "weapon/shot_tail_indoor_1.ogg",
            "ui/spot_hit.ogg",
            "radio/button_press.ogg",
        ] {
            assert!(bus.local_contact(path).is_none(), "expected dry path for {path}");
        }

        // Verify real rendered PCM: dry outdoors, bounded room reflections + tail in concrete room/hall.
        let clip = "weapon/tarkov_ak_bolt_rack_1.ogg";
        let (dry, _) = render_at_level(clip, None, false, &[], -6.0);
        let (field, _) = render_at_level(clip, Some(probe(EAR, 0., |_| None)), false, &[], -6.0);
        assert_eq!(dry, field, "weapon foley outdoors must remain bit-exact dry");

        let (room, _) = render_at_level(clip, Some(enclosed(3, "stone")), false, &[], -6.0);
        let (hall, _) = render_at_level(clip, Some(enclosed(12, "stone")), false, &[], -6.0);
        let wet_energy = |mix: &[f32]| {
            mix.iter()
                .zip(&dry)
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f32>()
        };
        let late_energy = |mix: &[f32]| {
            mix.iter()
                .zip(&dry)
                .rev()
                .take(76_800)
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f32>()
        };
        assert!(wet_energy(&room) > 0.0, "concrete room must add audible reflections");
        assert!(
            late_energy(&room) > 0.0 && late_energy(&hall) > 2.0 * late_energy(&room),
            "larger concrete hall must decay longer than small room"
        );
    }
}
