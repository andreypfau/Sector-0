//! Both radio panels use the same receiver controls and server messages.

use bevy::prelude::*;
use sector0_protocol::limits::{RADIO_FREQ_MAX_KHZ as MAX, RADIO_FREQ_MIN_KHZ as MIN};
use sector0_protocol::messages::{RadioDeviceControlMsg, RadioSpectrumSnapshotMsg};
use std::collections::HashMap;
use std::sync::Arc;
mod cab;
mod draw;
pub(crate) mod hardware;
pub(crate) mod model;
pub(crate) use draw::Display;

use cab::Cab;
use sector0_protocol::messages::RadioStateSyncMsg;

pub(super) struct Frame<'a> {
    pub dt: f32,
    pub time: f32,
    pub size: Vec2,
    pub pointer: RadioPointer,
    pub blocked: bool,
    pub left_hand: Option<bool>,
    pub preview: bool,
    pub tx: bool,
    pub asset_root: Option<&'a std::path::Path>,
    pub ctrl: &'a crate::vehicle::control::VehicleControlState,
    pub world: &'a crate::protocol_bridge::Sector0ClientWorldState,
    pub catalog: &'a crate::vehicle::catalog::VehicleSpecCatalog,
    pub camera: Quat,
}

pub(super) struct Feedback {
    pub cue: crate::audio::InterfaceCue,
    pub command: Option<RadioDeviceControlMsg>,
}

impl RadioUi {
    pub fn gain(&mut self, packet: &crate::audio::DecodedRadioRx) -> f32 {
        use sector0_radio::ReceiverKind;
        let station = match packet.receiver_kind {
            ReceiverKind::OwnHandheld => &mut self.hand,
            ReceiverKind::VehicleCab => {
                let Some(cab) = self.cabs.get_mut(&packet.receiver_id) else {
                    return 0.;
                };
                cab
            }
            ReceiverKind::PeerHandheld => return packet.gain,
        };
        if !station.tune.power
            || (station.tune.squelch && packet.signal_q < 0.15 && packet.jammer_01 < 0.15)
        {
            return 0.;
        }
        station.receive(&packet.samples);
        (packet.gain * station.tune.volume).clamp(0., 1.)
    }

    pub fn packet(&mut self, message: &sector0_protocol::ServerMessage, seat: Option<u32>) {
        use sector0_protocol::ServerMessage;
        match message {
            ServerMessage::RadioSpectrumSnapshot(s) => {
                let station = match s.device_kind {
                    0 => Some(&mut self.hand),
                    1 => seat.and_then(|id| self.cabs.get_mut(&id)),
                    _ => None,
                };
                if let Some(station) = station {
                    if !signal_locked(s) {
                        station.lock = None;
                    }
                    station.spectrum = Some(Arc::new(s.clone()));
                }
            }
            ServerMessage::RadioScanResult(s) => {
                let station = match s.target {
                    0 => Some(&mut self.hand),
                    1 => seat.and_then(|id| self.cabs.get_mut(&id)),
                    _ => None,
                };
                if let Some(station) = station
                    && station.tune.power
                    && (station.tune.scanning || station.hold <= 0.)
                    && !self
                        .panel
                        .is_some_and(|p| p.dragging() && p.vehicle().is_some() == (s.target == 1))
                {
                    station.tune.scanning = s.state == 0;
                    station.tune.freq = s.current_freq_khz.clamp(MIN, MAX);
                    station.lock = (s.state == 1).then_some(station.tune.freq);
                }
            }
            _ => {}
        }
    }

    pub fn wants_ptt(&mut self, key: bool, enabled: bool) -> bool {
        if !key {
            self.block_ptt = false;
        }
        if !enabled
            || !self.hand.tune.power
            || self.panel.is_some_and(|p| p.closing || p.cab.is_some())
        {
            self.block_ptt = key;
            if let Some(p) = &mut self.panel
                && matches!(p.capture, Some(Capture::Ptt))
            {
                p.capture = None;
            }
            return false;
        }
        (key && !self.block_ptt)
            || self
                .panel
                .is_some_and(|p| matches!(p.capture, Some(Capture::Ptt)))
    }

    pub fn update(
        &mut self,
        frame: Frame<'_>,
        keys: &mut ButtonInput<KeyCode>,
    ) -> Option<Feedback> {
        let p = frame.pointer;
        let prev = std::mem::replace(&mut self.prev, p);
        let dt = frame.dt;
        self.size = frame.size;
        self.aim = Cab::project(
            frame.ctrl,
            frame.world,
            frame.catalog,
            frame.camera,
            self.size,
        );
        if frame.blocked {
            self.panel = None;
            return None;
        }
        let mut feedback = None;
        let opening = self.panel.is_none();
        if opening {
            let click = p.right && !prev.right;
            let f6 = keys.clear_just_pressed(KeyCode::F6);
            let cab = self.aim.filter(|cab| cab.aimed);
            if frame.ctrl.is_seated() {
                if cab.is_none() || !(click || f6) {
                    return None;
                }
            } else {
                if !frame.preview && !(f6 || (click && frame.left_hand.is_some())) {
                    return None;
                }
                if self.model.is_none() {
                    let root = frame.asset_root?;
                    self.model = model::Model::load(root).map(Arc::new);
                }
                self.model.as_ref()?;
            }
            let mut view = Panel::new(
                cab,
                frame.left_hand.unwrap_or(false),
                click && !frame.preview,
            );
            let t = if let Some(id) = view.vehicle() {
                self.cabs.entry(id).or_default().tune
            } else {
                self.hand.tune
            };
            view.needle = normalized(t.freq);
            view.knob_vol = t.volume;
            if view.cab.is_none() {
                view.pose.snap(t, frame.tx);
            }
            self.panel = Some(view);
        }
        let view = self.panel.as_mut()?;
        if let Some(cab) = view.cab {
            let Some(live) = self.aim.filter(|a| a.id == cab.id) else {
                self.panel = None;
                return None;
            };
            view.cab = Some(live);
        } else if frame.ctrl.is_seated()
            || (view.require_held && frame.left_hand != Some(view.left_hand))
        {
            view.close();
        }
        if keys.clear_just_pressed(KeyCode::Escape) || keys.clear_just_pressed(KeyCode::F6) {
            view.close();
        }
        // Keep the entire close animation modal and prevent opening inventory.
        keys.clear_just_pressed(KeyCode::KeyE);
        let station = if let Some(id) = view.vehicle() {
            self.cabs.entry(id).or_default()
        } else {
            &mut self.hand
        };
        let layout = view.cab.map(|c| c.layout(self.size, view.lift()));
        if !opening && !view.closing {
            let hit = match (layout, self.model.as_deref()) {
                (Some(l), _) => l.hit(p.cursor),
                (None, Some(model)) => view.pose.pick(model, self.size, p.cursor),
                _ => None,
            };
            view.hover = hit.filter(|c| *c == Control::Power || station.tune.power);
            if let Some(l) = layout
                && p.right
                && !prev.right
                && !l.contains(p.cursor)
                && !view.dragging()
            {
                view.close();
            } else {
                if keys.clear_just_pressed(KeyCode::KeyR) {
                    view.reset();
                }
                let unit = layout.map_or((self.size.y / 480.).max(1.), |l| l.scale.y);
                let mut action = view.gesture(p, prev, hit, view.hover, unit);
                if action.is_none() && view.capture.is_none() {
                    action = [
                        (KeyCode::Space, Control::Power, 1),
                        (KeyCode::KeyS, Control::Scan, 1),
                        (
                            KeyCode::KeyQ,
                            if layout.is_some() {
                                Control::Mute
                            } else {
                                Control::Squelch
                            },
                            1,
                        ),
                        (KeyCode::ArrowRight, Control::Plus, 1),
                        (KeyCode::ArrowLeft, Control::Minus, -1),
                        (KeyCode::ArrowUp, Control::Volume, 1),
                        (KeyCode::ArrowDown, Control::Volume, -1),
                    ]
                    .into_iter()
                    .find(|(k, _, _)| keys.clear_just_pressed(*k))
                    .map(|(_, c, n)| (c, n));
                }
                if let Some((part, mut steps)) = action
                    && !view.closing
                {
                    if part == Control::Panorama {
                        steps = layout?.tune(p.cursor);
                    }
                    if let Some(sound) = station.apply(part, steps, p.shift) {
                        view.pose.press(part);
                        view.last_press = Some(part);
                        view.press_depth = 1.;
                        let command = station.tune.command(view.vehicle(), part == Control::Scan);
                        let (gain, rate) = station.feedback_mix(part, view.vehicle().is_some());
                        feedback = Some(Feedback {
                            cue: crate::audio::InterfaceCue {
                                clip: sound,
                                gain,
                                rate,
                            },
                            command: (!frame.preview).then_some(command),
                        });
                    }
                }
            }
        }
        view.advance(dt);
        if view.closing && view.phase <= 0. {
            self.panel = None;
            return feedback;
        }
        let k = 1. - (-dt * 16.).exp();
        view.needle += (normalized(station.tune.freq) - view.needle) * k;
        view.knob_vol += (station.tune.volume - view.knob_vol) * k;
        if view.cab.is_none()
            && let Some(model) = self.model.as_deref()
        {
            let tx = !view.closing && (frame.tx || matches!(view.capture, Some(Capture::Ptt)));
            let cursor_norm = (p.cursor / self.size.max(Vec2::ONE)) * 2. - Vec2::ONE;
            let orbiting = matches!(view.capture, Some(Capture::Orbit { moved: true, .. }));
            view.pose.animate_with_motion(
                station.tune,
                tx,
                frame.time,
                dt,
                view.lift(),
                view.orbit,
                cursor_norm,
                orbiting,
            );
            view.pose.place(
                model,
                self.size,
                view.left_hand,
                view.lift(),
                view.orbit,
                view.zoom,
            );
            view.pose.hover(model, view.hover);
        }
        feedback
    }

    fn station(&self, panel: Panel) -> Option<&Station> {
        match panel.vehicle() {
            Some(id) => self.cabs.get(&id),
            None => Some(&self.hand),
        }
    }

    pub fn status(&self) -> serde_json::Value {
        use serde_json::json;
        let Some(p) = self.panel else {
            return json!({"open":false, "cab_aimed":self.aim.is_some_and(|a| a.aimed), "cab_anchor":self.aim.map(|a| a.anchor.to_array())});
        };
        let mut points = serde_json::Map::new();
        if let Some(cab) = p.cab {
            let l = cab.layout(self.size, p.lift());
            for (part, x, y, w, h) in cab::BUTTONS {
                points.insert(
                    format!("{part:?}"),
                    json!(l.screen(Vec2::new(x + w * 0.5, y + h * 0.5)).to_array()),
                );
            }
            for (part, center, _) in cab::KNOBS {
                points.insert(format!("{part:?}"), json!(l.screen(center).to_array()));
            }
            points.insert(
                "Panorama".to_owned(),
                json!(l.screen(Vec2::new(182., 36.)).to_array()),
            );
        } else if let Some(m) = self.model.as_deref() {
            for (name, part) in model::PARTS {
                if let Some(pt) = p.pose.button_position(m, self.size, part) {
                    points.insert(name.to_owned(), json!(pt.to_array()));
                }
            }
        }
        let station = self.station(p);
        let t = station.map(|s| s.tune).unwrap_or_default();
        json!({"open":true, "vehicle":p.vehicle(), "left_hand":p.left_hand, "closing":p.closing,
            "orbit":p.orbit.to_array(),"zoom":p.zoom, "phase":p.phase,"buttons":points,
            "power":t.power,"freq_khz":t.freq,"volume":t.volume,"sql":t.squelch,"scanning":t.scanning,
            "locked":station.is_some_and(Station::locked), "rx":station.is_some_and(Station::receiving),
            "hover":p.hover.map(|h| format!("{h:?}")), "ptt_held":matches!(p.capture,Some(Capture::Ptt))})
    }
}

#[derive(Clone, Copy, Debug)]
enum Capture {
    Orbit {
        right: bool,
        start: Vec2,
        moved: bool,
    },
    Knob(Control, f32),
    Ptt,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Panel {
    cab: Option<Cab>,
    left_hand: bool,
    require_held: bool,
    phase: f32,
    closing: bool,
    target: Vec2,
    orbit: Vec2,
    target_zoom: f32,
    zoom: f32,
    capture: Option<Capture>,
    reset_window: f32,
    hover: Option<Control>,
    pose: model::Pose,
    needle: f32,
    knob_vol: f32,
    last_press: Option<Control>,
    press_depth: f32,
}

impl Panel {
    fn new(cab: Option<Cab>, left_hand: bool, require_held: bool) -> Self {
        Self {
            cab,
            left_hand,
            require_held,
            phase: 0.,
            closing: false,
            target: Vec2::ZERO,
            orbit: Vec2::ZERO,
            target_zoom: 1.,
            zoom: 1.,
            capture: None,
            reset_window: 0.,
            hover: None,
            pose: model::Pose::default(),
            needle: 0.,
            knob_vol: 0.,
            last_press: None,
            press_depth: 0.,
        }
    }

    fn vehicle(self) -> Option<u32> {
        self.cab.map(|cab| cab.id)
    }
    fn dragging(self) -> bool {
        matches!(self.capture, Some(Capture::Knob(..)))
    }
    fn reset(&mut self) {
        self.target = Vec2::ZERO;
        self.target_zoom = 1.;
        self.reset_window = 0.;
    }
    fn lift(self) -> f32 {
        if self.closing {
            self.phase * self.phase
        } else {
            1. - (1. - self.phase).powi(3)
        }
    }
    fn close(&mut self) {
        if !self.closing {
            self.phase = self.lift().sqrt();
            self.closing = true;
            self.capture = None;
            self.hover = None;
        }
    }
    fn advance(&mut self, dt: f32) {
        let duration = if self.closing {
            -0.26
        } else if self.cab.is_some() {
            0.36
        } else {
            0.34
        };
        self.phase = (self.phase + dt / duration).clamp(0., 1.);
        self.reset_window = (self.reset_window - dt).max(0.);
        self.press_depth = (self.press_depth - dt * 6.).max(0.);
        let k = 1. - (-dt * 22.).exp();
        self.orbit = self.orbit.lerp(self.target, k);
        self.zoom += (self.target_zoom - self.zoom) * k;
    }

    fn gesture(
        &mut self,
        p: RadioPointer,
        prev: RadioPointer,
        raw_hit: Option<Control>,
        hit: Option<Control>,
        scale: f32,
    ) -> Option<(Control, i32)> {
        let d = (p.cursor - prev.cursor) / scale.max(0.1);
        let down = p.left && !prev.left;
        let right = p.right && !prev.right;
        match self.capture {
            Some(Capture::Knob(part, mut accum)) if p.left => {
                accum += -d.y + 0.35 * d.x;
                let unit = if p.shift { 7.5 } else { 5.5 };
                let steps = (accum / unit).trunc() as i32;
                self.capture = Some(Capture::Knob(part, accum % unit));
                return (steps != 0).then_some((part, steps));
            }
            Some(Capture::Orbit {
                right,
                start,
                moved,
            }) => {
                let moved = moved || (p.cursor - start).length() >= 4. * scale;
                if moved {
                    self.target.x += d.x * 0.55;
                    self.target.y = (self.target.y + d.y * 0.42).clamp(-68., 68.);
                    self.reset_window = 0.;
                }
                let held = if right { p.right } else { p.left };
                if held {
                    self.capture = Some(Capture::Orbit {
                        right,
                        start,
                        moved,
                    });
                } else {
                    self.capture = None;
                    if right && !moved {
                        self.close();
                    }
                }
                return None;
            }
            Some(Capture::Ptt) if p.left => return None,
            Some(_) => self.capture = None,
            None => {}
        }
        if down && let Some(part) = hit {
            if part.knob() {
                self.capture = Some(Capture::Knob(part, 0.));
            } else if part == Control::Ptt {
                self.capture = Some(Capture::Ptt);
            } else {
                return Some((part, if part == Control::Minus { -1 } else { 1 }));
            }
        } else if (right || (down && raw_hit.is_none())) && self.cab.is_none() {
            if down && self.reset_window > 0. {
                self.reset();
            } else if down {
                self.reset_window = 0.32;
            }
            self.capture = Some(Capture::Orbit {
                right,
                start: p.cursor,
                moved: false,
            });
        }
        if p.wheel.is_finite() && p.wheel.abs() > 0.001 {
            let dir = p.wheel.signum() as i32;
            if let Some(part) = hit.filter(|c| c.knob()) {
                return Some((part, dir));
            }
            if self.cab.is_none() {
                self.target_zoom = (self.target_zoom + dir as f32 * 0.10).clamp(0.68, 1.60);
            }
        }
        None
    }
}

impl RadioUi {
    pub fn pose(&self) -> Option<model::Pose> {
        self.panel.filter(|p| p.cab.is_none()).map(|p| p.pose)
    }

    pub fn tick_timers(&mut self, dt: f32) {
        self.hand.tick_timers(dt);
        for cab in self.cabs.values_mut() {
            cab.tick_timers(dt);
        }
    }

    pub fn sync(&mut self, incoming: &RadioStateSyncMsg, dt: f32) {
        let drag = self.panel.filter(|p| p.dragging()).map(|p| p.vehicle());
        self.hand.sync(
            Tuning {
                power: incoming.handheld_power,
                freq: incoming.handheld_freq_khz,
                volume: incoming.handheld_vol,
                squelch: incoming.handheld_squelch,
                scanning: incoming.handheld_scanning,
            },
            drag == Some(None),
            dt,
        );
        self.cabs.retain(|id, _| {
            incoming
                .nearby_vehicle_radios
                .iter()
                .any(|r| r.vehicle_id == *id)
        });
        for v in &incoming.nearby_vehicle_radios {
            self.cabs.entry(v.vehicle_id).or_default().sync(
                Tuning {
                    power: v.power_on,
                    freq: v.freq_khz,
                    volume: v.vol_01,
                    squelch: true,
                    scanning: v.scanning,
                },
                drag == Some(Some(v.vehicle_id)),
                dt,
            );
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct RadioPointer {
    pub cursor: Vec2,
    pub left: bool,
    pub right: bool,
    pub wheel: f32,
    pub shift: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Control {
    Power,
    Ptt,
    Minus,
    Plus,
    Scan,
    Squelch,
    Frequency,
    Volume,
    Mute,
    Panorama,
}

impl Control {
    fn knob(self) -> bool {
        matches!(self, Self::Frequency | Self::Volume)
    }
}

fn step_frequency(freq: u32, steps: i32, fine: bool) -> u32 {
    let step = if fine { 50 } else { 100 };
    let freq = i64::from(freq.clamp(MIN, MAX));
    let offset = match steps.cmp(&0) {
        std::cmp::Ordering::Less => step - 1,
        std::cmp::Ordering::Equal => step / 2,
        std::cmp::Ordering::Greater => 0,
    };
    (((freq + offset) / step + i64::from(steps)) * step).clamp(i64::from(MIN), i64::from(MAX))
        as u32
}

fn normalized(freq: u32) -> f32 {
    (freq.clamp(MIN, MAX) - MIN) as f32 / (MAX - MIN) as f32
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Tuning {
    pub power: bool,
    pub freq: u32,
    pub volume: f32,
    pub squelch: bool,
    pub scanning: bool,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            power: false,
            freq: 88_000,
            volume: 0.75,
            squelch: true,
            scanning: false,
        }
    }
}

impl Tuning {
    fn command(self, vehicle: Option<u32>, scan_request: bool) -> RadioDeviceControlMsg {
        RadioDeviceControlMsg {
            target: u8::from(vehicle.is_some()),
            vehicle_id: vehicle.unwrap_or_default(),
            power_on: self.power,
            freq_khz: self.freq,
            volume_01: self.volume,
            squelch_on: vehicle.is_some() || self.squelch,
            scan_request,
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Station {
    pub tune: Tuning,
    restore: f32,
    hold: f32,
    vol_timer: f32,
    lock: Option<u32>,
    spectrum: Option<Arc<RadioSpectrumSnapshotMsg>>,
    wave: [f32; 128],
    dial_detents: [u8; 2],
    pub(super) rx: f32,
}

impl Default for Station {
    fn default() -> Self {
        Self {
            tune: Tuning::default(),
            restore: 0.75,
            hold: 0.,
            vol_timer: 0.,
            lock: None,
            spectrum: None,
            wave: [0.; 128],
            dial_detents: [0; 2],
            rx: 0.,
        }
    }
}

fn signal_locked(s: &RadioSpectrumSnapshotMsg) -> bool {
    s.rx_kind != 0 && s.detune_01 < 0.15 && s.signal_q > 0.25
}

impl Station {
    fn locked(&self) -> bool {
        self.tune.power
            && !self.tune.scanning
            && (self.lock == Some(self.tune.freq)
                || self.spectrum.as_deref().is_some_and(signal_locked))
    }

    fn receiving(&self) -> bool {
        self.tune.power
            && (self.rx > 0.
                || self
                    .spectrum
                    .as_deref()
                    .is_some_and(|s| s.rx_kind != 0 && s.signal_q >= 0.08))
    }

    fn tick_timers(&mut self, dt: f32) {
        self.hold = (self.hold - dt).max(0.);
        self.vol_timer = (self.vol_timer - dt).max(0.);
        self.rx = (self.rx - dt).max(0.);
    }

    fn sync(&mut self, mut incoming: Tuning, dragging: bool, dt: f32) {
        self.tick_timers(dt);
        if dragging || self.hold > 0. {
            return;
        }
        incoming.freq = incoming.freq.clamp(MIN, MAX);
        incoming.volume = if incoming.volume.is_finite() {
            incoming.volume.clamp(0., 1.)
        } else {
            0.75
        };
        if !incoming.power || incoming.scanning || self.lock != Some(incoming.freq) {
            self.lock = None;
        }
        if incoming.volume > 0.005 {
            self.restore = incoming.volume;
        }
        self.tune = incoming;
    }

    fn feedback_mix(&mut self, part: Control, cab: bool) -> (f32, f32) {
        match part {
            Control::Power => (0.85, 1.),
            Control::Mute if self.tune.volume <= 0.005 => (0.78, 0.94),
            Control::Mute => (0.78, 1.06),
            Control::Squelch => (0.78, if self.tune.squelch { 1.06 } else { 0.94 }),
            Control::Plus | Control::Minus | Control::Panorama => {
                (if cab { 0.72 } else { 0.74 }, 1.)
            }
            Control::Frequency | Control::Volume => {
                let [volume, frequency] = &mut self.dial_detents;
                let detent = if part == Control::Frequency && cab {
                    frequency
                } else {
                    volume
                };
                *detent = (*detent + 1) & 3;
                (
                    if cab { 0.72 } else { 0.74 },
                    0.94 + f32::from(*detent) * 0.04,
                )
            }
            _ => (0.78, 1.),
        }
    }

    fn apply(&mut self, control: Control, steps: i32, fine: bool) -> Option<&'static str> {
        if !self.tune.power && control != Control::Power {
            return None;
        }
        let old = self.tune;
        let t = &mut self.tune;
        match control {
            Control::Power => {
                t.power = !t.power;
                t.scanning = false;
            }
            Control::Plus | Control::Minus | Control::Frequency => {
                t.freq = step_frequency(t.freq, steps, fine);
            }
            Control::Panorama => t.freq = step_frequency(steps.max(0) as u32, 0, fine),
            Control::Scan => t.scanning = !t.scanning,
            Control::Squelch => t.squelch = !t.squelch,
            Control::Volume => {
                t.volume = (t.volume * 20. + steps as f32).round().clamp(0., 20.) / 20.;
            }
            Control::Mute => {
                t.volume = if t.volume > 0.005 { 0. } else { self.restore };
            }
            Control::Ptt => return None,
        }
        if old == *t {
            return None;
        }
        if old.freq != t.freq {
            t.scanning = false;
            self.spectrum = None;
        }
        if old.freq != t.freq || !t.power || t.scanning {
            self.lock = None;
        }
        if old.volume != t.volume {
            if t.volume > 0.005 {
                self.restore = t.volume;
            }
            self.vol_timer = 1.2;
        }
        self.hold = 0.35;
        Some(match control {
            Control::Power if t.power => "radio/power_on.ogg",
            Control::Power => "radio/power_off.ogg",
            Control::Frequency | Control::Volume | Control::Panorama => "radio/knob_tick.ogg",
            _ => "radio/button_press.ogg",
        })
    }

    pub(super) fn receive(&mut self, samples: &[i16]) {
        if samples.is_empty() {
            return;
        }
        self.rx = 0.35;
        // Match the Java oscilloscope. Render the newest consecutive samples,
        // keeping the previous tail if the decoder delivers a short fragment.
        let count = self.wave.len().min(samples.len());
        self.wave.rotate_left(count);
        for (v, s) in self.wave.iter_mut().rev().zip(samples.iter().rev()) {
            *v = f32::from(*s) / 32768.;
        }
    }
}

#[derive(Default, Debug)]
pub(super) struct RadioUi {
    pub hand: Station,
    pub cabs: HashMap<u32, Station>,
    pub panel: Option<Panel>,
    pub block_ptt: bool,
    model: Option<Arc<model::Model>>,
    prev: RadioPointer,
    size: Vec2,
    aim: Option<cab::Cab>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_progress_and_signal_loss_stay_on_the_target_receiver() {
        use sector0_protocol::ServerMessage;
        use sector0_protocol::messages::RadioScanResultMsg;
        let mut ui = RadioUi::default();
        ui.hand.tune.power = true;
        let cab = ui.cabs.entry(9).or_default();
        cab.tune.power = true;
        cab.tune.scanning = true;
        let scan = |state, freq| {
            ServerMessage::RadioScanResult(RadioScanResultMsg {
                target: 1,
                state,
                current_freq_khz: freq,
            })
        };
        ui.packet(&scan(0, 97_600), Some(9));
        ui.packet(&scan(1, 97_700), Some(9));
        assert_eq!(ui.hand.tune.freq, 88_000);
        let cab = ui.cabs.get(&9).unwrap();
        assert_eq!(cab.tune.freq, 97_700);
        assert_eq!(cab.lock, Some(97_700));
        assert!(!cab.tune.scanning);
        let mut lost = crate::tactical::radio_ew::sample_qa_radio_spectrum(97_700, false);
        lost.device_kind = 1;
        lost.signal_q = 0.;
        lost.rx_kind = 0;
        ui.packet(&ServerMessage::RadioSpectrumSnapshot(lost), Some(9));
        assert_eq!(ui.cabs.get(&9).unwrap().lock, None);
    }

    #[test]
    fn actual_screen_clicks_generate_one_command_and_item_loss_closes() {
        let root = crate::vehicle::catalog::default_assets_root();
        let world = crate::protocol_bridge::Sector0ClientWorldState::default();
        let ctrl = crate::vehicle::control::VehicleControlState::default();
        let catalog = crate::vehicle::catalog::VehicleSpecCatalog::default();
        let mut keys = ButtonInput::default();
        let mut ui = RadioUi::default();
        ui.hand.tune.power = true;
        let frame = |pointer, left_hand| Frame {
            dt: 0.1,
            time: 1.,
            size: Vec2::new(1366., 768.),
            pointer,
            blocked: false,
            left_hand,
            preview: false,
            tx: false,
            asset_root: Some(&root),
            ctrl: &ctrl,
            world: &world,
            catalog: &catalog,
            camera: Quat::IDENTITY,
        };
        let mut p = RadioPointer {
            right: true,
            ..Default::default()
        };
        assert!(ui.update(frame(p, None), &mut keys).is_none());
        p.right = false;
        ui.update(frame(p, None), &mut keys);
        p.right = true;
        ui.update(frame(p, Some(true)), &mut keys);
        p.right = false;
        for _ in 0..4 {
            ui.update(frame(p, Some(true)), &mut keys);
        }
        let panel = ui.panel.unwrap();
        assert!(!panel.closing && panel.phase == 1. && panel.left_hand);
        p.cursor = panel
            .pose
            .button_position(ui.model.as_ref().unwrap(), ui.size, Control::Plus)
            .unwrap();
        p.left = true;
        p.shift = true;
        let feedback = ui.update(frame(p, Some(true)), &mut keys).unwrap();
        let cmd = feedback.command.unwrap();
        assert_eq!((cmd.target, cmd.vehicle_id, cmd.freq_khz), (0, 0, 88_050));
        assert_eq!(feedback.cue.clip, "radio/button_press.ogg");
        assert!(ui.update(frame(p, Some(true)), &mut keys).is_none());
        p.left = false;
        ui.update(frame(p, None), &mut keys);
        assert!(ui.panel.unwrap().closing);
        for _ in 0..3 {
            ui.update(frame(p, None), &mut keys);
        }
        assert!(ui.panel.is_none());
    }

    #[test]
    fn double_click_after_releasing_the_first_empty_click_resets_zoom_and_angles() {
        let mut p = Panel::new(None, false, false);
        p.target_zoom = 1.5;
        p.target = Vec2::new(72., 32.);
        let up = RadioPointer::default();
        let down = RadioPointer { left: true, ..up };
        p.gesture(down, up, None, None, 1.);
        p.advance(0.06);
        p.gesture(up, down, None, None, 1.);
        p.advance(0.05);
        p.gesture(down, up, None, None, 1.);
        assert_eq!(p.target, Vec2::ZERO);
        assert_eq!(p.target_zoom, 1.);
    }

    #[test]
    fn ptt_drops_on_close_or_lost_focus_and_does_not_restart_while_held() {
        let mut ui = RadioUi::default();
        ui.hand.tune.power = true;
        let mut p = Panel::new(None, false, false);
        p.capture = Some(Capture::Ptt);
        ui.panel = Some(p);
        assert!(ui.wants_ptt(false, true));
        assert!(!ui.wants_ptt(true, false));
        assert!(!ui.wants_ptt(true, true));
        assert!(!ui.wants_ptt(false, true));
        assert!(ui.wants_ptt(true, true));
        ui.panel.as_mut().unwrap().close();
        assert!(!ui.wants_ptt(true, true));
        ui.panel = None;
        assert!(!ui.wants_ptt(true, true));
    }

    #[test]
    fn cab_feedback_separates_dial_ticks_button_steps_and_the_two_mute_clicks() {
        let mut station = Station::default();
        for (i, pitch) in [0.98, 1.02, 1.06, 0.94, 0.98].into_iter().enumerate() {
            let (level, rate) = station.feedback_mix(Control::Frequency, true);
            assert!(
                (level - 0.72).abs() < 0.001 && (rate - pitch).abs() < 0.001,
                "tick {i} {level} {rate}"
            );
        }
        let (_, rate) = station.feedback_mix(Control::Volume, true);
        assert!(
            (rate - 0.98).abs() < 0.001,
            "knobs must have independent detents"
        );
        assert_eq!(station.feedback_mix(Control::Plus, true), (0.72, 1.));
        assert_eq!(station.feedback_mix(Control::Scan, true), (0.78, 1.));
        assert_eq!(station.feedback_mix(Control::Power, true), (0.85, 1.));
        station.tune.power = true;
        station.apply(Control::Mute, 1, false);
        assert_eq!(station.feedback_mix(Control::Mute, true), (0.78, 0.94));
        station.apply(Control::Mute, 1, false);
        assert_eq!(station.feedback_mix(Control::Mute, true), (0.78, 1.06));
    }

    #[test]
    fn radio_scope_keeps_the_last_128_consecutive_samples_across_packets() {
        let mut station = Station::default();
        let samples: Vec<i16> = (0..640).collect();
        station.receive(&samples);
        station.receive(&[-32768, 0, 16384]);
        station.receive(&[]);
        let expected: Vec<f32> = (515..640)
            .map(|s| s as f32 / 32768.)
            .chain([-1., 0., 0.5])
            .collect();
        assert_eq!(station.wave.len(), expected.len());
        assert_eq!(&station.wave[..], &expected[..]);
    }

    #[test]
    fn response_from_another_cab_does_not_use_the_handheld_gain() {
        use sector0_radio::ReceiverKind;
        let mut ui = RadioUi::default();
        ui.hand.tune.power = false;
        let cab = ui.cabs.entry(7).or_default();
        cab.tune.power = true;
        cab.tune.volume = 0.3;
        let mut packet = crate::audio::DecodedRadioRx {
            samples: vec![8000; 640],
            gain: 0.5,
            signal_q: 0.9,
            jammer_01: 0.,
            receiver_id: 7,
            receiver_kind: ReceiverKind::VehicleCab,
            stream_id: 1,
        };
        assert_eq!(ui.gain(&packet), 0.15);
        assert!(ui.cabs.get(&7).unwrap().wave.iter().any(|v| *v > 0.2));
        ui.cabs.get_mut(&7).unwrap().tune.volume = 0.;
        assert_eq!(ui.gain(&packet), 0.);
        packet.receiver_kind = ReceiverKind::OwnHandheld;
        assert_eq!(ui.gain(&packet), 0.);
    }

    #[test]
    fn right_drag_never_closes_and_knob_capture_cannot_orbit() {
        let mut panel = Panel::new(None, false, false);
        let mut p = RadioPointer {
            cursor: Vec2::splat(300.),
            right: true,
            ..Default::default()
        };
        panel.gesture(p, RadioPointer::default(), None, None, 1.);
        let previous = p;
        p.cursor.x += 60.;
        panel.gesture(p, previous, None, None, 1.);
        let previous = p;
        p.right = false;
        panel.gesture(p, previous, None, None, 1.);
        assert!(!panel.closing && panel.target.x > 0.);
        let orbit = panel.target;
        let previous = p;
        p.left = true;
        panel.gesture(p, previous, Some(Control::Volume), Some(Control::Volume), 1.);
        let previous = p;
        p.cursor.y -= 13.;
        p.right = true;
        assert_eq!(
            panel.gesture(p, previous, None, None, 1.),
            Some((Control::Volume, 2))
        );
        assert_eq!(panel.target, orbit);
    }

    #[test]
    fn radio_sync_routes_each_receiver_and_honors_scan_stop() {
        use sector0_protocol::messages::{RadioStateSyncMsg, VehicleRadioVisual};
        let mut ui = RadioUi::default();
        let packet = RadioStateSyncMsg {
            handheld_present: true,
            handheld_power: true,
            handheld_freq_khz: 88_000,
            handheld_vol: 0.6,
            handheld_squelch: true,
            handheld_tx: false,
            handheld_scanning: false,
            nearby_vehicle_radios: vec![
                VehicleRadioVisual {
                    vehicle_id: 1,
                    power_on: true,
                    freq_khz: 72_250,
                    vol_01: 0.5,
                    scanning: true,
                },
                VehicleRadioVisual {
                    vehicle_id: 2,
                    power_on: true,
                    freq_khz: 91_400,
                    vol_01: 0.25,
                    scanning: false,
                },
            ],
            active_peers_tx: vec![],
        };
        ui.sync(&packet, 0.1);
        let cab = ui.cabs.get_mut(&1).unwrap();
        cab.apply(Control::Frequency, 1, false);
        let cmd = cab.tune.command(Some(1), false);
        assert!(!cab.tune.scanning && !cmd.scan_request);
        assert_eq!((cmd.target, cmd.vehicle_id, cmd.freq_khz), (1, 1, 72_300));
        ui.sync(&packet, 0.1);
        assert_eq!(ui.cabs.get(&1).unwrap().tune.freq, 72_300);
        assert_eq!(ui.cabs.get(&2).unwrap().tune.freq, 91_400);
        assert_eq!(ui.hand.tune.freq, 88_000);
    }

    #[test]
    fn radio_steps_from_off_grid_then_stops_silently_at_band_edges() {
        assert_eq!(step_frequency(88_050, 1, false), 88_100);
        assert_eq!(step_frequency(88_050, -2, false), 87_900);
        assert_eq!(step_frequency(88_100, 1, true), 88_150);
        assert_eq!(step_frequency(88_149, 0, true), 88_150);
        let mut station = Station::default();
        station.tune.power = true;
        station.tune.freq = 108_000;
        station.tune.scanning = true;
        assert!(station.apply(Control::Frequency, 1, false).is_none());
        assert!(station.tune.scanning);
        assert!(station.apply(Control::Minus, -1, false).is_some());
        assert!(!station.tune.scanning);
        station.tune.freq = 30_000;
        assert!(station.apply(Control::Minus, -1, false).is_none());
    }

    #[test]
    fn mute_restores_the_same_receiver_and_remote_changes_wait_for_release() {
        let mut station = Station::default();
        let remote = Tuning {
            power: true,
            volume: 0.35,
            ..Default::default()
        };
        station.sync(remote, false, 0.);
        station.apply(Control::Mute, 1, false);
        assert_eq!(station.tune.volume, 0.);
        station.sync(remote, false, 0.15);
        assert_eq!(station.tune.volume, 0.);
        station.apply(Control::Mute, 1, false);
        assert_eq!(station.tune.volume, 0.35);
        station.apply(Control::Volume, 3, false);
        station.sync(remote, true, 0.8);
        assert_eq!(station.tune.volume, 0.5);
        station.sync(remote, false, 0.4);
        assert_eq!(station.tune.volume, 0.35);
    }

    #[test]
    fn clicking_disabled_button_when_off_does_not_start_orbit() {
        let root = crate::vehicle::catalog::default_assets_root();
        let world = crate::protocol_bridge::Sector0ClientWorldState::default();
        let ctrl = crate::vehicle::control::VehicleControlState::default();
        let catalog = crate::vehicle::catalog::VehicleSpecCatalog::default();
        let mut keys = ButtonInput::default();
        let mut ui = RadioUi::default();
        ui.hand.tune.power = false;
        let frame = |pointer| Frame {
            dt: 0.1,
            time: 1.,
            size: Vec2::new(1280., 720.),
            pointer,
            blocked: false,
            left_hand: Some(false),
            preview: false,
            tx: false,
            asset_root: Some(&root),
            ctrl: &ctrl,
            world: &world,
            catalog: &catalog,
            camera: Quat::IDENTITY,
        };
        let mut p = RadioPointer {
            right: true,
            ..Default::default()
        };
        ui.update(frame(p), &mut keys);
        p.right = false;
        for _ in 0..5 {
            ui.update(frame(p), &mut keys);
        }
        let panel = ui.panel.unwrap();
        let plus = panel
            .pose
            .button_position(ui.model.as_ref().unwrap(), ui.size, Control::Plus)
            .unwrap();
        p.cursor = plus;
        p.left = true;
        ui.update(frame(p), &mut keys);
        p.cursor.x += 80.;
        ui.update(frame(p), &mut keys);
        assert_eq!(
            ui.panel.unwrap().target,
            Vec2::ZERO,
            "dragging over disabled front button while powered off must not orbit"
        );
    }
}
