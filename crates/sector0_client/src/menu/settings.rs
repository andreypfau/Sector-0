use super::{ClientOptions, MenuAction, MenuButton, MenuRect, VIEW_DISTANCE_DEFAULT};
use mcrs_minecraft_client_options::{
    FOV_RANGE, MAX_FRAMERATE_RANGE, MAX_FRAMERATE_STEP, VIEW_DISTANCE_RANGE,
};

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
}

impl Setting {
    pub const ALL: [Self; 10] = [
        Self::Distance,
        Self::Brightness,
        Self::SmoothLight,
        Self::Clouds,
        Self::Transparency,
        Self::Fov,
        Self::Sensitivity,
        Self::Fps,
        Self::Vsync,
        Self::Fullscreen,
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
        }
    }

    pub fn toggle(self, o: &ClientOptions) -> Option<bool> {
        Some(match self {
            Self::SmoothLight => o.smooth_light,
            Self::Clouds => o.clouds,
            Self::Transparency => o.improved_transparency,
            Self::Vsync => o.vsync,
            Self::Fullscreen => o.fullscreen,
            _ => return None,
        })
    }

    pub fn value(self, o: &ClientOptions) -> String {
        match self {
            Self::Distance => o.view_distance.unwrap_or(VIEW_DISTANCE_DEFAULT).to_string(),
            Self::Brightness => format!("{:.0}%", o.brightness * 100.),
            Self::Sensitivity => format!("{:.0}%", o.sensitivity * 100.),
            Self::Fov => format!("{}°", o.fov),
            Self::Fps if o.max_framerate == *MAX_FRAMERATE_RANGE.end() => "НЕТ".into(),
            Self::Fps => o.max_framerate.to_string(),
            _ => if self.toggle(o) == Some(true) {
                "ВКЛ"
            } else {
                "ВЫКЛ"
            }
            .to_owned(),
        }
    }

    pub(super) fn adjust(self, o: &mut ClientOptions, step: i16) {
        let n = step.signum();
        let percentage = |v: f32| ((v * 100.).round() + f32::from(n) * 5.).clamp(0., 100.) / 100.;
        match self {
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
    pub rows: [MenuRect; 10],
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
    let oy = ((h - 542. * s) * 0.5).round();
    let rect = |x: f32, y: f32, width: f32, height: f32| {
        MenuRect::new(ox + x * s, oy + y * s, width * s, height * s)
    };
    let mut buttons = Vec::with_capacity(18);
    let rows = std::array::from_fn(|i| {
        let x = 34. + (i / 5) as f32 * 462.;
        let y = 140. + (i % 5) as f32 * 60.;
        let field = Setting::ALL[i];
        let row = rect(x, y, 430., 52.);
        if field.toggle(&ClientOptions::default()).is_some() {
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
            rect: rect(x, 461., width, 50.),
            label,
            action,
        });
    }
    SettingsLayout {
        panel: rect(0., 0., 960., 542.),
        rows,
        buttons,
    }
}
