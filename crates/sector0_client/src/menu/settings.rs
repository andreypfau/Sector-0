use super::{ClientOptions, MenuAction, MenuButton, MenuRect, VIEW_DISTANCE_DEFAULT};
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HudOptions {
    pub hotbar: HotbarMode,
    pub heading: bool,
}

impl Default for HudOptions {
    fn default() -> Self {
        Self {
            hotbar: HotbarMode::Auto,
            heading: true,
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    Distance,
    Brightness,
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
}

impl Setting {
    pub const ALL: [Self; 12] = [
        Self::Distance,
        Self::Brightness,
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
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Distance => "ДАЛЬНОСТЬ В ЧАНКАХ",
            Self::Brightness => "ЯРКОСТЬ",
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
            Self::Sensitivity => format!("{:.0}%", o.sensitivity * 100.),
            Self::Fov => format!("{}°", o.fov),
            Self::Fps if o.max_framerate == *MAX_FRAMERATE_RANGE.end() => "НЕТ".into(),
            Self::Fps => o.max_framerate.to_string(),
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
            Self::Sensitivity => o.sensitivity = percentage(o.sensitivity),
            Self::SmoothLight => o.smooth_light ^= true,
            Self::Clouds => o.clouds ^= true,
            Self::Transparency => o.improved_transparency ^= true,
            Self::Vsync => o.vsync ^= true,
            Self::Fullscreen => o.fullscreen ^= true,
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
    let oy = ((h - 602. * s) * 0.5).round();
    let rect = |x: f32, y: f32, width: f32, height: f32| {
        MenuRect::new(ox + x * s, oy + y * s, width * s, height * s)
    };
    let mut buttons = Vec::with_capacity(20);
    let mut index = 0;
    let rows = Setting::ALL.map(|field| {
        let x = 34. + (index / 6) as f32 * 462.;
        let y = 140. + (index % 6) as f32 * 60.;
        index += 1;
        let row = rect(x, y, 430., 52.);
        if field.toggle(&SettingsDraft::default()).is_some() {
            buttons.push(MenuButton {
                rect: row,
                label: "",
                action: MenuAction::Adjust(field, 1),
            });
        } else {
            for (dx, label, delta) in [(288., "-", -1), (382., "+", 1)] {
                buttons.push(MenuButton {
                    rect: rect(x + dx, y + 7., 38., 38.),
                    label,
                    action: MenuAction::Adjust(field, delta),
                });
            }
        }
        row
    });
    for (x, width, label, action) in [
        (34., 166., "НАЗАД", MenuAction::Cancel),
        (212., 220., "ПО УМОЛЧАНИЮ", MenuAction::Defaults),
        (684., 242., "ПРИМЕНИТЬ", MenuAction::Apply),
    ] {
        buttons.push(MenuButton {
            rect: rect(x, 521., width, 50.),
            label,
            action,
        });
    }
    SettingsLayout {
        panel: rect(0., 0., 960., 602.),
        rows,
        buttons,
    }
}
