use super::{ClientOptions, MenuAction, MenuButton, MenuRect, VIEW_DISTANCE_DEFAULT};
use bevy::prelude::{ButtonInput, KeyCode};
use mcrs_minecraft_client_options::{
    FOV_RANGE, MAX_FRAMERATE_RANGE, MAX_FRAMERATE_STEP, VIEW_DISTANCE_RANGE,
};
use serde::{Deserialize, Serialize};
use std::{io, path::Path};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HotbarMode {
    #[default]
    Auto,
    Always,
}

fn default_volume_100() -> u8 {
    100
}

fn default_weapons_volume() -> u8 {
    75
}

fn default_sharpness_50() -> u8 {
    50
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HudOptions {
    pub hotbar: HotbarMode,
    pub heading: bool,
    pub radio_ptt: PttKey,
    #[serde(default = "default_volume_100")]
    pub master_volume: u8,
    #[serde(default = "default_weapons_volume")]
    pub weapons_volume: u8,
    #[serde(default = "default_volume_100")]
    pub world_volume: u8,
    #[serde(default = "default_volume_100")]
    pub radio_volume: u8,
    #[serde(default = "default_sharpness_50")]
    pub sharpness: u8,
}

impl Default for HudOptions {
    fn default() -> Self {
        Self {
            hotbar: HotbarMode::Auto,
            heading: true,
            radio_ptt: PttKey::AltLeft,
            master_volume: 100,
            weapons_volume: 75,
            world_volume: 100,
            radio_volume: 100,
            sharpness: 50,
        }
    }
}

// Keep the mcrs options file and its serializer independent of Sector-0 settings.
impl HudOptions {
    pub(super) fn read(path: &Path) -> Self {
        match std::fs::read(path)
            .and_then(|bytes| serde_json::from_slice(&bytes).map_err(io::Error::other))
        {
            Ok(options) => options,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Self::default(),
            Err(error) => {
                tracing::warn!(%error, path = %path.display(), "Cannot load HUD settings");
                Self::default()
            }
        }
    }

    pub(super) fn save(self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let bytes = serde_json::to_vec_pretty(&self).map_err(io::Error::other)?;
        std::fs::write(path, bytes)
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SettingsDraft {
    pub client: ClientOptions,
    pub hud: HudOptions,
    pub binding_ptt: bool,
}

// Store physical keys so switching between Russian and Latin layouts
// doesn't change the binding. Unknown names never start transmission.
macro_rules! ptt_keys {
    ($($key:ident => $name:literal),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        pub enum PttKey {
            $($key,)+
            #[serde(other)]
            Unbound,
        }

        impl PttKey {
            pub fn label(self) -> &'static str {
                match self {
                    $(Self::$key => $name,)+
                    Self::Unbound => "НЕТ",
                }
            }

            fn from_code(code: KeyCode) -> Option<Self> {
                match code {
                    $(KeyCode::$key => Some(Self::$key),)+
                    KeyCode::Delete | KeyCode::Backspace => Some(Self::Unbound),
                    _ => None,
                }
            }

            pub(crate) fn held(self, keys: &ButtonInput<KeyCode>) -> bool {
                match self {
                    $(Self::$key => keys.pressed(KeyCode::$key),)+
                    Self::Unbound => false,
                }
            }
        }
    };
}

ptt_keys! {
    AltLeft => "ЛЕВЫЙ ALT", AltRight => "ПРАВЫЙ ALT",
    ControlLeft => "ЛЕВЫЙ CTRL", ControlRight => "ПРАВЫЙ CTRL",
    ShiftLeft => "ЛЕВЫЙ SHIFT", ShiftRight => "ПРАВЫЙ SHIFT",
    CapsLock => "CAPS LOCK", Tab => "TAB", Space => "ПРОБЕЛ",
    Home => "HOME", End => "END", PageUp => "PAGE UP", PageDown => "PAGE DOWN",
    ArrowUp => "ВВЕРХ", ArrowDown => "ВНИЗ", ArrowLeft => "ВЛЕВО", ArrowRight => "ВПРАВО",
    Insert => "INSERT", Pause => "PAUSE", ScrollLock => "SCROLL LOCK",
    Backquote => "Ё", Backslash => "BACKSLASH", BracketLeft => "[", BracketRight => "]",
    Comma => ",", Period => ".", Slash => "/", Minus => "-", Equal => "=",
    Quote => "'", Semicolon => ";", NumpadAdd => "NUM +", NumpadSubtract => "NUM -",
    NumpadMultiply => "NUM *", NumpadDivide => "NUM /", NumpadDecimal => "NUM .",
    KeyA => "A", KeyB => "B", KeyC => "C", KeyD => "D", KeyE => "E", KeyF => "F",
    KeyG => "G", KeyH => "H", KeyI => "I", KeyJ => "J", KeyK => "K", KeyL => "L",
    KeyM => "M", KeyN => "N", KeyO => "O", KeyP => "P", KeyQ => "Q", KeyR => "R",
    KeyS => "S", KeyT => "T", KeyU => "U", KeyV => "V", KeyW => "W", KeyX => "X",
    KeyY => "Y", KeyZ => "Z",
    Digit0 => "0", Digit1 => "1", Digit2 => "2", Digit3 => "3", Digit4 => "4",
    Digit5 => "5", Digit6 => "6", Digit7 => "7", Digit8 => "8", Digit9 => "9",
    Numpad0 => "NUM 0", Numpad1 => "NUM 1", Numpad2 => "NUM 2", Numpad3 => "NUM 3",
    Numpad4 => "NUM 4", Numpad5 => "NUM 5", Numpad6 => "NUM 6", Numpad7 => "NUM 7",
    Numpad8 => "NUM 8", Numpad9 => "NUM 9",
    F1 => "F1", F2 => "F2", F3 => "F3", F4 => "F4", F5 => "F5", F6 => "F6",
    F7 => "F7", F8 => "F8", F9 => "F9", F10 => "F10", F11 => "F11", F12 => "F12",
    F13 => "F13", F14 => "F14", F15 => "F15", F16 => "F16", F17 => "F17", F18 => "F18",
    F19 => "F19", F20 => "F20", F21 => "F21", F22 => "F22", F23 => "F23", F24 => "F24",
}

impl SettingsDraft {
    pub(super) fn capture_key(&mut self, keys: &ButtonInput<KeyCode>) {
        if keys.just_pressed(KeyCode::Escape) {
            self.binding_ptt = false;
        } else if let Some(key) = keys.get_just_pressed().copied().find_map(PttKey::from_code) {
            self.hud.radio_ptt = key;
            self.binding_ptt = false;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    Distance,
    Brightness,
    Sharpness,
    SmoothLight,
    Clouds,
    Transparency,
    Fov,
    Sensitivity,
    Fps,
    Vsync,
    Fullscreen,
    Hotbar,
    Heading,
    MasterVolume,
    WeaponsVolume,
    WorldVolume,
    RadioVolume,
}

impl Setting {
    pub const ALL: [Self; 17] = [
        Self::Distance,
        Self::Brightness,
        Self::Sharpness,
        Self::SmoothLight,
        Self::Clouds,
        Self::Transparency,
        Self::Fps,
        Self::Fov,
        Self::Sensitivity,
        Self::Vsync,
        Self::Fullscreen,
        Self::Hotbar,
        Self::Heading,
        Self::MasterVolume,
        Self::WeaponsVolume,
        Self::WorldVolume,
        Self::RadioVolume,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Distance => "ДАЛЬНОСТЬ В ЧАНКАХ",
            Self::Brightness => "ЯРКОСТЬ",
            Self::Sharpness => "РЕЗКОСТЬ",
            Self::SmoothLight => "МЯГКОЕ ОСВЕЩЕНИЕ",
            Self::Clouds => "ОБЛАКА",
            Self::Transparency => "УЛУЧШ. ПРОЗРАЧНОСТЬ",
            Self::Fov => "ПОЛЕ ЗРЕНИЯ",
            Self::Sensitivity => "ЧУВСТВИТЕЛЬНОСТЬ МЫШИ",
            Self::Fps => "ЛИМИТ FPS",
            Self::Vsync => "ВЕРТ. СИНХРОНИЗАЦИЯ",
            Self::Fullscreen => "ПОЛНЫЙ ЭКРАН",
            Self::Hotbar => "ПАНЕЛЬ ПРЕДМЕТОВ",
            Self::Heading => "ШКАЛА НАПРАВЛЕНИЯ",
            Self::MasterVolume => "ОБЩАЯ ГРОМКОСТЬ",
            Self::WeaponsVolume => "ГРОМКОСТЬ ВЫСТРЕЛОВ",
            Self::WorldVolume => "ТЕХНИКА И МИР",
            Self::RadioVolume => "РАЦИЯ И ИНТЕРФЕЙС",
        }
    }

    pub fn toggle(self, draft: &SettingsDraft) -> Option<bool> {
        let o = &draft.client;
        Some(match self {
            Self::Hotbar => draft.hud.hotbar == HotbarMode::Always,
            Self::Heading => draft.hud.heading,
            Self::SmoothLight => o.smooth_light,
            Self::Clouds => o.clouds,
            Self::Transparency => o.improved_transparency,
            Self::Vsync => o.vsync,
            Self::Fullscreen => o.fullscreen,
            _ => return None,
        })
    }

    pub fn value(self, draft: &SettingsDraft) -> String {
        let o = &draft.client;
        match self {
            Self::Hotbar => match draft.hud.hotbar {
                HotbarMode::Auto => "АВТО".into(),
                HotbarMode::Always => "ВСЕГДА".into(),
            },
            Self::Distance => o.view_distance.unwrap_or(VIEW_DISTANCE_DEFAULT).to_string(),
            Self::Brightness => format!("{:.0}%", o.brightness * 100.),
            Self::Sharpness => format!("{}%", draft.hud.sharpness.min(100)),
            Self::Sensitivity => format!("{:.0}%", o.sensitivity * 100.),
            Self::Fov => format!("{}°", o.fov),
            Self::Fps if o.max_framerate == *MAX_FRAMERATE_RANGE.end() => "НЕТ".into(),
            Self::Fps => o.max_framerate.to_string(),
            Self::MasterVolume => format!("{}%", draft.hud.master_volume.min(100)),
            Self::WeaponsVolume => format!("{}%", draft.hud.weapons_volume.min(100)),
            Self::WorldVolume => format!("{}%", draft.hud.world_volume.min(100)),
            Self::RadioVolume => format!("{}%", draft.hud.radio_volume.min(100)),
            _ => if self.toggle(draft) == Some(true) {
                "ВКЛ"
            } else {
                "ВЫКЛ"
            }
            .to_owned(),
        }
    }

    pub(super) fn adjust(self, draft: &mut SettingsDraft, step: i16) {
        let o = &mut draft.client;
        let n = step.signum();
        let percentage = |v: f32| ((v * 100.).round() + f32::from(n) * 5.).clamp(0., 100.) / 100.;
        match self {
            Self::Hotbar => {
                draft.hud.hotbar = match draft.hud.hotbar {
                    HotbarMode::Auto => HotbarMode::Always,
                    HotbarMode::Always => HotbarMode::Auto,
                }
            }
            Self::Heading => draft.hud.heading ^= true,
            Self::Distance => {
                let d = o.view_distance.unwrap_or(VIEW_DISTANCE_DEFAULT);
                o.view_distance = Some(
                    d.saturating_add_signed(n as i8)
                        .clamp(*VIEW_DISTANCE_RANGE.start(), *VIEW_DISTANCE_RANGE.end()),
                );
            }
            Self::Fov => {
                o.fov = o
                    .fov
                    .saturating_add_signed(n as i8)
                    .clamp(*FOV_RANGE.start(), *FOV_RANGE.end())
            }
            Self::Fps => {
                o.max_framerate = o
                    .max_framerate
                    .saturating_add_signed(n * MAX_FRAMERATE_STEP as i16)
                    .clamp(*MAX_FRAMERATE_RANGE.start(), *MAX_FRAMERATE_RANGE.end())
            }
            Self::Brightness => o.brightness = percentage(o.brightness),
            Self::Sharpness => {
                draft.hud.sharpness = (i16::from(draft.hud.sharpness) + n * 10).clamp(0, 100) as u8;
            }
            Self::Sensitivity => o.sensitivity = percentage(o.sensitivity),
            Self::SmoothLight => o.smooth_light ^= true,
            Self::Clouds => o.clouds ^= true,
            Self::Transparency => o.improved_transparency ^= true,
            Self::Vsync => o.vsync ^= true,
            Self::Fullscreen => o.fullscreen ^= true,
            Self::MasterVolume => {
                draft.hud.master_volume = (i16::from(draft.hud.master_volume) + n * 5).clamp(0, 100) as u8;
            }
            Self::WeaponsVolume => {
                draft.hud.weapons_volume = (i16::from(draft.hud.weapons_volume) + n * 5).clamp(0, 100) as u8;
            }
            Self::WorldVolume => {
                draft.hud.world_volume = (i16::from(draft.hud.world_volume) + n * 5).clamp(0, 100) as u8;
            }
            Self::RadioVolume => {
                draft.hud.radio_volume = (i16::from(draft.hud.radio_volume) + n * 5).clamp(0, 100) as u8;
            }
        }
    }
}

pub struct SettingsLayout {
    pub panel: MenuRect,
    pub rows: [MenuRect; Setting::ALL.len()],
    pub buttons: Vec<MenuButton>,
}

impl SettingsLayout {
    pub fn hit_test(&self, x: f32, y: f32) -> Option<MenuAction> {
        self.buttons
            .iter()
            .find(|b| b.rect.contains(x, y))
            .map(|b| b.action)
    }
}

pub fn settings_layout(w: f32, h: f32) -> SettingsLayout {
    let s = (w / 1040.).min(h / 720.);
    let ox = ((w - 960. * s) * 0.5).round();
    let oy = ((h - 684. * s) * 0.5).round();
    let rect = |x: f32, y: f32, width: f32, height: f32| {
        MenuRect::new(ox + x * s, oy + y * s, width * s, height * s)
    };
    let mut buttons = Vec::with_capacity(32);
    let mut index = 0usize;
    let rows = Setting::ALL.map(|field| {
        let (x, y, row_h) = if index < 7 {
            (34., 113. + index as f32 * 44., 41.)
        } else if index < 13 {
            (496., 113. + (index - 7) as f32 * 44., 41.)
        } else {
            let a = index - 13;
            (34. + (a / 2) as f32 * 462., 452. + (a % 2) as f32 * 50., 44.)
        };
        index += 1;
        let row = rect(x, y, 430., row_h);
        if field.toggle(&SettingsDraft::default()).is_some() {
            buttons.push(MenuButton {
                rect: row,
                label: "",
                action: MenuAction::Adjust(field, 1),
            });
        } else {
            for (dx, label, delta) in [(288., "-", -1), (382., "+", 1)] {
                buttons.push(MenuButton {
                    rect: rect(x + dx, y + 3., 38., row_h - 6.),
                    label,
                    action: MenuAction::Adjust(field, delta),
                });
            }
        }
        row
    });
    buttons.push(MenuButton {
        rect: rect(34., 558., 892., 44.),
        label: "",
        action: MenuAction::BindPtt,
    });
    for (x, width, label, action) in [
        (34., 166., "НАЗАД", MenuAction::Cancel),
        (212., 220., "ПО УМОЛЧАНИЮ", MenuAction::Defaults),
        (684., 242., "ПРИМЕНИТЬ", MenuAction::Apply),
    ] {
        buttons.push(MenuButton {
            rect: rect(x, 616., width, 48.),
            label,
            action,
        });
    }
    SettingsLayout {
        panel: rect(0., 0., 960., 684.),
        rows,
        buttons,
    }
}
