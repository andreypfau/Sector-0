pub(crate) mod editor;
use bevy::clipboard::{Clipboard, ClipboardRead};
use std::net::{SocketAddr, ToSocketAddrs};

use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};
use mcrs_minecraft_client::config::MAX_VIEW_DISTANCE;
use mcrs_minecraft_client_options::{ClientOptions, VIEW_DISTANCE_DEFAULT};
use mcrs_minecraft_gui_screen::{
    Backdrop, EscapeRule, ScreenEntry, ScreenReplace, TopScreen, WorldPause, WorldShown,
};
use mcrs_minecraft_network::client::{ConnectionEnd, ConnectionEnded, JoinRequest};

use crate::tactical::radio_ew::Sector0ServerIp;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MenuFocusField {
    #[default]
    Server,
    Username,
}

impl MenuFocusField {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Server => "server",
            Self::Username => "username",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuAction {
    FocusServer,
    FocusUsername,
    Settings,
    Adjust(Setting, i16),
    BindPtt,
    Defaults,
    Apply,
    Cancel,
    Resume,
    Advanced,
    Disconnect,
    ViewDistDelta(i16),
    SetViewDist(u8),
    Connect,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MenuRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl MenuRect {
    #[must_use]
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    #[must_use]
    pub fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }

    #[must_use]
    pub fn center(self) -> (f32, f32) {
        (self.x + self.w * 0.5, self.y + self.h * 0.5)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MenuButton {
    pub rect: MenuRect,
    pub label: &'static str,
    pub action: MenuAction,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MenuLayout {
    pub panel: MenuRect,
    pub server_field: MenuRect,
    pub username_field: MenuRect,
    pub chunks_row: MenuRect,
    pub chunk_buttons: [MenuButton; 5],
    pub connect_btn: MenuRect,
    pub settings_btn: MenuRect,
    pub quit_btn: MenuRect,
    pub status_box: MenuRect,
}

impl MenuLayout {
    #[must_use]
    pub fn hit_test(&self, px: f32, py: f32) -> Option<MenuAction> {
        if self.server_field.contains(px, py) {
            return Some(MenuAction::FocusServer);
        }
        if self.username_field.contains(px, py) {
            return Some(MenuAction::FocusUsername);
        }
        for btn in &self.chunk_buttons {
            if btn.rect.contains(px, py) {
                return Some(btn.action);
            }
        }
        if self.connect_btn.contains(px, py) {
            return Some(MenuAction::Connect);
        }
        if self.settings_btn.contains(px, py) {
            return Some(MenuAction::Settings);
        }
        if self.quit_btn.contains(px, py) {
            return Some(MenuAction::Quit);
        }
        None
    }
}

/// Shared physical-pixel layout used 1:1 by both `hud_2d` rendering and `menu` pointer hit-testing.
#[must_use]
pub fn build_menu_layout(w: f32, h: f32) -> MenuLayout {
    let s = (w / 580.).min(h / 720.);
    let ox = (w * 0.075).round();
    let oy = ((h - 530. * s) * 0.5).round();
    let rect = |x: f32, y: f32, width: f32, height: f32| {
        MenuRect::new(ox + x * s, oy + y * s, width * s, height * s)
    };
    let chunk_buttons = [
        (171., 34., "-", MenuAction::ViewDistDelta(-2)),
        (211., 34., "+", MenuAction::ViewDistDelta(2)),
        (260., 46., "12", MenuAction::SetViewDist(12)),
        (312., 46., "32", MenuAction::SetViewDist(32)),
        (364., 46., "50", MenuAction::SetViewDist(50)),
    ]
    .map(|(x, width, label, action)| MenuButton {
        rect: rect(x, 304., width, 34.),
        label,
        action,
    });
    MenuLayout {
        panel: rect(0., 0., 410., 530.),
        server_field: rect(0., 136., 410., 50.),
        username_field: rect(0., 228., 410., 50.),
        chunks_row: rect(0., 304., 410., 34.),
        chunk_buttons,
        connect_btn: rect(0., 370., 410., 58.),
        settings_btn: rect(0., 440., 240., 48.),
        quit_btn: rect(252., 440., 158., 48.),
        status_box: rect(0., 506., 410., 40.),
    }
}

mod settings;
pub use settings::{HotbarMode, HudOptions, Setting, SettingsDraft, settings_layout};
mod pause;
pub use pause::pause_layout;

#[derive(Resource, Debug, Clone)]
pub struct Sector0MenuState {
    pub(crate) edit: editor::Editor,
    pub server_input: String,
    pub username_input: String,
    pub focus: MenuFocusField,
    pub status_text: String,
    pub status_is_error: bool,
    pub connecting: bool,
    pub connect_requested: bool,
    pub visible: bool,
    pub hovered: Option<MenuAction>,
    /// Some only while editing. The live resource is committed once, on Apply.
    pub settings: Option<SettingsDraft>,
    pub hud: HudOptions,
    hud_path: Option<std::path::PathBuf>,
    pub paused: bool,
    pause_request: Option<MenuAction>,
    pub auto_connect_pending: bool,
    was_in_world: bool,
}

impl Default for Sector0MenuState {
    fn default() -> Self {
        Self {
            edit: editor::Editor::default(),
            server_input: "127.0.0.1:25565".to_owned(),
            username_input: "Player375".to_owned(),
            focus: MenuFocusField::Server,
            status_text: String::new(),
            settings: None,
            hud: HudOptions::default(),
            hud_path: None,
            paused: false,
            pause_request: None,
            status_is_error: false,
            connecting: false,
            connect_requested: false,
            visible: false,
            hovered: None,
            auto_connect_pending: false,
            was_in_world: false,
        }
    }
}

/// The native screen stack owns input focus. The Sector-0 HUD draws the title and background.
#[derive(Component)]
struct Sector0TitleScreen;

pub struct Sector0MenuPlugin {
    pub default_server: String,
    pub default_username: String,
    pub auto_connect: bool,
}

impl Plugin for Sector0MenuPlugin {
    fn build(&self, app: &mut App) {
        let hud_path = app
            .world()
            .get_resource::<mcrs_minecraft_client::config::Knobs>()
            .and_then(|knobs| knobs.options_file())
            .map(|path| path.with_extension("sector0-hud.json"));
        app.insert_resource(Sector0MenuState {
            hud: hud_path
                .as_deref()
                .map(HudOptions::read)
                .unwrap_or_default(),
            hud_path,
            server_input: self.default_server.clone(),
            username_input: self.default_username.clone(),
            auto_connect_pending: self.auto_connect,
            ..Default::default()
        })
        .add_observer(mcrs_minecraft_gui_screen::despawn_without_entry::<pause::PauseScreen>)
        .add_systems(
            Update,
            (
                pause::open
                    .after(crate::tactical::gear_ui::poll_gear_ui_controls)
                    .before(mcrs_minecraft_gui_screen::close_top_screen),
                update_menu_visibility_and_disconnect,
                handle_menu_pointer_input,
                handle_menu_keyboard_input,
                pause::finish,
                pause::sync_hud,
                process_connect_request,
            )
                .chain(),
        );
    }
}

pub fn resolve_socket_addr(raw: &str) -> Option<SocketAddr> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(sock) = trimmed.parse::<SocketAddr>() {
        return Some(sock);
    }
    let with_port = if trimmed.contains(':') {
        trimmed.to_owned()
    } else {
        format!("{trimmed}:25565")
    };
    with_port.to_socket_addrs().ok()?.next()
}

pub fn format_connection_end(reason: &ConnectionEnd) -> (String, bool) {
    match reason {
        ConnectionEnd::Left => ("СОЕДИНЕНИЕ ЗАКРЫТО".to_owned(), false),
        ConnectionEnd::JoinFailed(msg) => (format!("ОШИБКА ВХОДА / {msg}"), true),
        ConnectionEnd::Lost(msg) => (format!("СВЯЗЬ ПОТЕРЯНА / {msg}"), true),
        ConnectionEnd::Kicked(_) => ("СЕРВЕР ОТКЛЮЧИЛ ВАС".to_owned(), true),
        other => (format!("ОТКЛЮЧЕНО ({other:?})"), true),
    }
}

pub fn apply_menu_action(
    action: MenuAction,
    menu: &mut Sector0MenuState,
    options: Option<&mut ClientOptions>,
) -> bool {
    match action {
        MenuAction::FocusServer => {
            menu.focus = MenuFocusField::Server;
            false
        }
        MenuAction::FocusUsername => {
            menu.focus = MenuFocusField::Username;
            false
        }
        MenuAction::Settings => {
            menu.settings = options.copied().map(|client| SettingsDraft {
                client,
                hud: menu.hud,
                binding_ptt: false,
            });
            menu.hovered = None;
            false
        }
        MenuAction::BindPtt => {
            if let Some(draft) = &mut menu.settings {
                draft.binding_ptt ^= true;
            }
            false
        }
        MenuAction::Adjust(field, delta) => {
            if let Some(draft) = &mut menu.settings {
                draft.binding_ptt = false;
                field.adjust(draft, delta);
            }
            false
        }
        MenuAction::Defaults => {
            if let Some(draft) = &mut menu.settings {
                draft.binding_ptt = false;
                draft.hud = HudOptions::default();
                let draft = &mut draft.client;
                let defaults = ClientOptions::default();
                // Preserve options outside this screen, such as GUI scale.
                let (gui, operator, effects) = (
                    draft.gui_scale,
                    draft.operator_items_tab,
                    draft.fov_effect_scale,
                );
                *draft = defaults;
                draft.gui_scale = gui;
                draft.operator_items_tab = operator;
                draft.fov_effect_scale = effects;
            }
            false
        }
        MenuAction::Apply | MenuAction::Cancel => {
            if let Some(draft) = menu.settings.take()
                && action == MenuAction::Apply
                && let Some(live) = options
                && draft.client.validate().is_ok()
            {
                *live = draft.client;
                if draft.hud != menu.hud {
                    menu.hud = draft.hud;
                    if let Some(path) = menu.hud_path.as_deref()
                        && let Err(error) = menu.hud.save(path)
                    {
                        tracing::warn!(%error, path = %path.display(), "Cannot save HUD settings");
                    }
                }
            }
            menu.hovered = None;
            false
        }
        MenuAction::ViewDistDelta(delta) => {
            if let Some(opts) = options {
                let cur = i16::from(opts.view_distance.unwrap_or(VIEW_DISTANCE_DEFAULT));
                let next = (cur + delta).clamp(2, i16::from(MAX_VIEW_DISTANCE)) as u8;
                opts.view_distance = Some(next);
            }
            false
        }
        MenuAction::SetViewDist(val) => {
            if let Some(opts) = options {
                opts.view_distance = Some(val.clamp(2, MAX_VIEW_DISTANCE));
            }
            false
        }
        MenuAction::Connect => {
            menu.connect_requested = true;
            false
        }
        MenuAction::Resume | MenuAction::Disconnect | MenuAction::Advanced => {
            if menu.paused {
                menu.pause_request = Some(action);
            }
            false
        }
        MenuAction::Quit => true,
    }
}

#[allow(clippy::too_many_arguments)]
fn update_menu_visibility_and_disconnect(
    mut commands: Commands,
    world_shown: Option<Res<WorldShown>>,
    mut ended: MessageReader<ConnectionEnded>,
    mut menu: ResMut<Sector0MenuState>,
    title_screens: Query<(Entity, Has<TopScreen>), With<Sector0TitleScreen>>,
    pauses: Query<(Entity, Has<TopScreen>), With<pause::PauseScreen>>,
    mut cursors: Query<&mut CursorOptions, With<PrimaryWindow>>,
) {
    for ev in ended.read() {
        let (msg, is_err) = format_connection_end(&ev.reason);
        menu.status_text = msg;
        menu.status_is_error = is_err;
        menu.connecting = false;
        menu.auto_connect_pending = false;
    }

    let in_world = world_shown
        .as_deref()
        .is_some_and(|w| *w == WorldShown::Shown);

    if in_world {
        menu.visible = false;
        menu.paused = pauses.iter().any(|(_, top)| top);
        if !menu.paused || !menu.was_in_world {
            menu.settings = None;
        }
        menu.connecting = false;
        menu.hovered = None;
        menu.auto_connect_pending = false;
        for (entity, _) in &title_screens {
            commands
                .entity(entity)
                .try_remove::<(ScreenEntry, TopScreen)>()
                .try_despawn();
        }
        if !menu.was_in_world {
            for mut cursor in &mut cursors {
                cursor.grab_mode = CursorGrabMode::Locked;
                cursor.visible = false;
            }
        }
        menu.was_in_world = true;
        return;
    }

    for (entity, _) in &pauses {
        commands.entity(entity).try_despawn();
    }
    if menu.was_in_world {
        menu.settings = None;
        menu.pause_request = None;
    }
    menu.paused = false;
    menu.was_in_world = false;
    let show = !menu.auto_connect_pending;
    menu.visible = show;

    if show {
        let has_top = title_screens.iter().any(|(_, is_top)| is_top);
        if !has_top {
            for (entity, _) in &title_screens {
                commands.entity(entity).try_despawn();
            }
            commands.spawn((
                Sector0TitleScreen,
                ScreenEntry {
                    replace: ScreenReplace::All,
                },
                Backdrop::None,
                EscapeRule::Refuse,
                WorldPause::Pause,
            ));
        }
        for mut cursor in &mut cursors {
            if cursor.grab_mode != CursorGrabMode::None {
                cursor.grab_mode = CursorGrabMode::None;
            }
            if !cursor.visible {
                cursor.visible = true;
            }
        }
    } else {
        menu.hovered = None;
    }
}

fn handle_menu_pointer_input(
    windows: Query<&Window, With<PrimaryWindow>>,
    buttons: Res<ButtonInput<MouseButton>>,
    mut menu: ResMut<Sector0MenuState>,
    mut options: Option<ResMut<ClientOptions>>,
    mut exit: MessageWriter<AppExit>,
) {
    if !menu.visible && !menu.paused {
        menu.hovered = None;
        return;
    }
    let (w, h, cursor_px) = windows
        .iter()
        .next()
        .map(|win| {
            (
                win.physical_width().max(1) as f32,
                win.physical_height().max(1) as f32,
                win.physical_cursor_position(),
            )
        })
        .unwrap_or((1280.0, 720.0, None));
    menu.hovered = cursor_px.and_then(|pos| {
        if menu.settings.is_some() {
            settings_layout(w, h).hit_test(pos.x, pos.y)
        } else if menu.paused {
            pause_layout(w, h)
                .into_iter()
                .find(|b| b.rect.contains(pos.x, pos.y))
                .map(|b| b.action)
        } else {
            build_menu_layout(w, h).hit_test(pos.x, pos.y)
        }
    });

    if buttons.just_pressed(MouseButton::Left)
        && let Some(action) = menu.hovered
    {
        if let Some(pos) = cursor_px
            && matches!(action, MenuAction::FocusServer | MenuAction::FocusUsername)
        {
            let layout = build_menu_layout(w, h);
            let server = action == MenuAction::FocusServer;
            let (field, value) = if server {
                (layout.server_field, &menu.server_input)
            } else {
                (layout.username_field, &menu.username_input)
            };
            let scale = layout.panel.w / 410.;
            let current = if server == (menu.focus == MenuFocusField::Server) {
                menu.edit
            } else {
                editor::Editor::default()
            };
            let offset = ((pos.x - field.x - 16. * scale) / (6. * 2.35 * scale))
                .round()
                .max(0.) as usize;
            let target = (offset + current.scroll(value)).min(value.chars().count());
            menu.edit.go(target, false);
        }
        if dispatch(action, &mut menu, options.as_mut()) {
            exit.write(AppExit::Success);
        }
    }
}

// Avoid signalling an options change (and writing options.json) just for focusing a field.
fn dispatch(
    action: MenuAction,
    menu: &mut Sector0MenuState,
    options: Option<&mut ResMut<ClientOptions>>,
) -> bool {
    if menu.connecting && action != MenuAction::Quit {
        return false;
    }
    let mut next = options.as_ref().map(|o| ***o);
    let quit = apply_menu_action(action, menu, next.as_mut());
    if let (Some(next), Some(live)) = (next, options) {
        live.set_if_neq(next);
    }
    quit
}

fn handle_menu_keyboard_input(
    mut clipboard: Option<ResMut<Clipboard>>,
    mut options: Option<ResMut<ClientOptions>>,
    mut key_events: MessageReader<KeyboardInput>,
    keys: Res<ButtonInput<KeyCode>>,
    mut menu: ResMut<Sector0MenuState>,
) {
    if !menu.visible && !menu.paused {
        key_events.clear();
        return;
    }
    let enter = keys.just_pressed(KeyCode::Enter) || keys.just_pressed(KeyCode::NumpadEnter);
    if let Some(draft) = menu.settings.as_mut().filter(|d| d.binding_ptt) {
        draft.capture_key(&keys);
        key_events.clear();
        return;
    }
    if menu.settings.is_some() || menu.connecting {
        if keys.just_pressed(KeyCode::Escape) {
            dispatch(MenuAction::Cancel, &mut menu, options.as_mut());
        } else if enter {
            dispatch(MenuAction::Apply, &mut menu, options.as_mut());
        }
        key_events.clear();
        return;
    }
    if menu.paused {
        if keys.just_pressed(KeyCode::Escape) || enter {
            menu.pause_request = Some(MenuAction::Resume);
        }
        key_events.clear();
        return;
    }
    if keys.just_pressed(KeyCode::Tab) {
        menu.edit = editor::Editor::default();
        menu.focus = match menu.focus {
            MenuFocusField::Server => MenuFocusField::Username,
            MenuFocusField::Username => MenuFocusField::Server,
        };
    }
    if enter {
        menu.connect_requested = true;
        key_events.clear();
        return;
    }
    let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
    let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    let menu = &mut *menu;
    let text = match menu.focus {
        MenuFocusField::Server => &mut menu.server_input,
        MenuFocusField::Username => &mut menu.username_input,
    };
    let edit = &mut menu.edit;
    for ev in key_events.read().filter(|e| e.state.is_pressed()) {
        let n = text.chars().count();
        let pos = edit.position(text);
        if ctrl {
            match ev.key_code {
                KeyCode::KeyA => edit.select_all(text),
                KeyCode::KeyC | KeyCode::KeyX if !edit.range(text).is_empty() => {
                    if let Some(cb) = clipboard.as_deref_mut() {
                        let copied = cb.set_text(edit.selected(text).to_owned()).is_ok();
                        if copied && ev.key_code == KeyCode::KeyX {
                            edit.replace(text, "");
                        }
                    }
                }
                KeyCode::KeyV if !ev.repeat => {
                    if let Some(cb) = clipboard.as_deref_mut()
                        && let ClipboardRead::Ready(Ok(paste)) = cb.fetch_text()
                    {
                        if edit.range(text).is_empty() && text == "127.0.0.1:25565" {
                            edit.select_all(text);
                        }
                        edit.replace(text, paste.lines().next().unwrap_or_default().trim());
                    }
                }
                KeyCode::Backspace => {
                    edit.select_all(text);
                    edit.replace(text, "");
                }
                KeyCode::ArrowLeft | KeyCode::ArrowRight => {
                    edit.caret = Some(pos);
                    edit.go(
                        if ev.key_code == KeyCode::ArrowLeft {
                            0
                        } else {
                            n
                        },
                        shift,
                    );
                }
                _ => {}
            }
            continue;
        }
        match ev.key_code {
            KeyCode::ArrowLeft | KeyCode::ArrowRight => {
                edit.step(text, ev.key_code == KeyCode::ArrowLeft, shift)
            }
            KeyCode::Home | KeyCode::End => {
                edit.caret = Some(pos);
                edit.go(if ev.key_code == KeyCode::Home { 0 } else { n }, shift);
            }
            KeyCode::Backspace | KeyCode::Delete => {
                edit.remove(text, ev.key_code == KeyCode::Backspace)
            }
            _ => {
                if let Key::Character(chars) = &ev.logical_key {
                    edit.replace(text, chars)
                }
            }
        }
    }
}

fn process_connect_request(
    mut menu: ResMut<Sector0MenuState>,
    options: Option<Res<ClientOptions>>,
    mut server_ip: ResMut<Sector0ServerIp>,
    mut joins: MessageWriter<JoinRequest>,
) {
    if !menu.connect_requested {
        return;
    }
    menu.connect_requested = false;
    let Some(addr) = resolve_socket_addr(&menu.server_input) else {
        menu.connecting = false;
        menu.status_is_error = true;
        menu.status_text = "ПРОВЕРЬТЕ АДРЕС СЕРВЕРА".to_owned();
        return;
    };
    let username = menu.username_input.trim().to_owned();
    if username.is_empty() {
        menu.connecting = false;
        menu.status_is_error = true;
        menu.status_text = "ВВЕДИТЕ ПОЗЫВНОЙ".to_owned();
        return;
    }
    let view_distance = options
        .as_deref()
        .and_then(|o| o.view_distance)
        .unwrap_or(VIEW_DISTANCE_DEFAULT)
        .clamp(2, MAX_VIEW_DISTANCE);
    server_ip.0 = addr.ip();
    menu.connecting = true;
    menu.status_is_error = false;
    menu.status_text = format!("СОЕДИНЕНИЕ С {addr}...");
    joins.write(JoinRequest {
        server: addr,
        username,
        profile_id: None,
        view_distance,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotbar_options_are_independent_and_persist_only_on_apply() {
        let path = std::env::temp_dir().join(format!("sector0-hud-{}.json", std::process::id()));
        let mut menu = Sector0MenuState {
            hud_path: Some(path.clone()),
            ..default()
        };
        let mut client = ClientOptions::default();
        let original = client;
        for action in [
            MenuAction::Settings,
            MenuAction::Adjust(Setting::Hotbar, 1),
            MenuAction::Cancel,
        ] {
            apply_menu_action(action, &mut menu, Some(&mut client));
        }
        assert_eq!(menu.hud, HudOptions::default());
        assert!(!path.exists());
        for action in [
            MenuAction::Settings,
            MenuAction::Adjust(Setting::Hotbar, 1),
            MenuAction::Adjust(Setting::Heading, 1),
            MenuAction::Apply,
        ] {
            apply_menu_action(action, &mut menu, Some(&mut client));
        }
        assert_eq!(menu.hud.hotbar, HotbarMode::Always);
        assert!(!menu.hud.heading);
        assert_eq!(HudOptions::read(&path), menu.hud);
        assert_eq!(client, original);
        for action in [
            MenuAction::Settings,
            MenuAction::Defaults,
            MenuAction::Apply,
        ] {
            apply_menu_action(action, &mut menu, Some(&mut client));
        }
        assert_eq!(HudOptions::read(&path), HudOptions::default());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn ptt_capture_can_cancel_clear_or_commit_without_changing_other_options() {
        let path = std::env::temp_dir().join(format!("sector0-key-{}.json", std::process::id()));
        std::fs::write(&path, r#"{"heading":false,"hotbar":"always"}"#).unwrap();
        let mut menu = Sector0MenuState {
            hud: HudOptions::read(&path),
            hud_path: Some(path.clone()),
            ..default()
        };
        let mut options = ClientOptions::default();
        let mut action = |menu: &mut Sector0MenuState, a| {
            apply_menu_action(a, menu, Some(&mut options));
        };
        let capture = |menu: &mut Sector0MenuState, code| {
            let mut keys = ButtonInput::default();
            keys.press(code);
            menu.settings.as_mut().unwrap().capture_key(&keys);
            assert!(!menu.settings.unwrap().binding_ptt);
        };
        assert_eq!(menu.hud.radio_ptt, settings::PttKey::AltLeft);
        action(&mut menu, MenuAction::Settings);
        action(&mut menu, MenuAction::BindPtt);
        capture(&mut menu, KeyCode::Numpad4);
        assert_eq!(menu.settings.unwrap().hud.radio_ptt.label(), "NUM 4");
        assert_eq!(HudOptions::read(&path), menu.hud);
        action(&mut menu, MenuAction::BindPtt);
        capture(&mut menu, KeyCode::Escape);
        action(&mut menu, MenuAction::Apply);
        let saved = HudOptions::read(&path);
        assert_eq!(saved.radio_ptt, settings::PttKey::Numpad4);
        assert!(!saved.heading && saved.hotbar == HotbarMode::Always);
        action(&mut menu, MenuAction::Settings);
        action(&mut menu, MenuAction::Defaults);
        action(&mut menu, MenuAction::Cancel);
        assert_eq!(menu.hud, saved);
        action(&mut menu, MenuAction::Settings);
        action(&mut menu, MenuAction::BindPtt);
        capture(&mut menu, KeyCode::Delete);
        action(&mut menu, MenuAction::Apply);
        assert_eq!(HudOptions::read(&path).radio_ptt, settings::PttKey::Unbound);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn settings_only_change_live_options_on_apply() {
        let mut menu = Sector0MenuState::default();
        let mut live = ClientOptions::default();
        live.gui_scale = 3;
        let original = live;
        for action in [
            MenuAction::Settings,
            MenuAction::Adjust(Setting::Fov, 1),
            MenuAction::Adjust(Setting::Clouds, 1),
            MenuAction::Cancel,
        ] {
            apply_menu_action(action, &mut menu, Some(&mut live));
        }
        assert_eq!(live, original);
        assert!(menu.settings.is_none());
        apply_menu_action(MenuAction::Settings, &mut menu, Some(&mut live));
        for field in Setting::ALL {
            for step in [-1, 1] {
                for _ in 0..110 {
                    apply_menu_action(MenuAction::Adjust(field, step), &mut menu, Some(&mut live));
                    assert!(menu.settings.unwrap().client.validate().is_ok());
                }
            }
        }
        assert_eq!(live, original);
        for action in [
            MenuAction::Defaults,
            MenuAction::Adjust(Setting::Fov, 1),
            MenuAction::Apply,
        ] {
            apply_menu_action(action, &mut menu, Some(&mut live));
        }
        assert!(live.fov > original.fov);
        assert_eq!(live.gui_scale, 3);
        assert!(menu.settings.is_none());
        assert!(!menu.connect_requested);
    }

    #[test]
    fn settings_hitboxes_fit_and_are_disjoint() {
        for (w, h) in [(640., 360.), (1024., 768.), (1920., 1080.), (2560., 1080.)] {
            let layout = settings_layout(w, h);
            for btn in &layout.buttons {
                let r = btn.rect;
                assert!(r.x >= 0. && r.y >= 0. && r.x + r.w <= w && r.y + r.h <= h);
                let (x, y) = r.center();
                assert_eq!(layout.hit_test(x, y), Some(btn.action));
                assert_eq!(
                    layout
                        .buttons
                        .iter()
                        .filter(|b| b.rect.contains(x, y))
                        .count(),
                    1
                );
            }
        }
    }

    #[test]
    fn resolve_socket_addr_accepts_ip_and_default_port() {
        let with_port = resolve_socket_addr("127.0.0.1:25590");
        assert_eq!(with_port.map(|a| a.port()), Some(25590));
        let default_port = resolve_socket_addr("127.0.0.1");
        assert_eq!(default_port.map(|a| a.port()), Some(25565));
        assert!(resolve_socket_addr("   ").is_none());
    }

    #[test]
    fn menu_layout_hit_tests_all_controls_and_stays_in_viewport() {
        let layout = build_menu_layout(1280.0, 720.0);
        assert!(layout.panel.x >= 0.0 && layout.panel.x + layout.panel.w <= 1280.0);
        assert!(layout.panel.y >= 0.0 && layout.panel.y + layout.panel.h <= 720.0);

        let (sx, sy) = layout.server_field.center();
        assert_eq!(layout.hit_test(sx, sy), Some(MenuAction::FocusServer));
        let (ux, uy) = layout.username_field.center();
        assert_eq!(layout.hit_test(ux, uy), Some(MenuAction::FocusUsername));
        let (cx, cy) = layout.connect_btn.center();
        assert_eq!(layout.hit_test(cx, cy), Some(MenuAction::Connect));
        let (qx, qy) = layout.quit_btn.center();
        assert_eq!(layout.hit_test(qx, qy), Some(MenuAction::Quit));
        for btn in &layout.chunk_buttons {
            let (bx, by) = btn.rect.center();
            assert_eq!(layout.hit_test(bx, by), Some(btn.action));
        }
        assert_eq!(layout.hit_test(4.0, 4.0), None);
    }

    #[test]
    fn menu_actions_update_focus_view_distance_and_connect_flag() {
        let mut menu = Sector0MenuState::default();
        let mut opts = ClientOptions::default();

        assert!(!apply_menu_action(
            MenuAction::FocusUsername,
            &mut menu,
            Some(&mut opts)
        ));
        assert_eq!(menu.focus, MenuFocusField::Username);

        assert!(!apply_menu_action(
            MenuAction::SetViewDist(50),
            &mut menu,
            Some(&mut opts)
        ));
        assert_eq!(opts.view_distance, Some(50));

        assert!(!apply_menu_action(
            MenuAction::ViewDistDelta(-2),
            &mut menu,
            Some(&mut opts)
        ));
        assert_eq!(opts.view_distance, Some(48));

        assert!(!apply_menu_action(
            MenuAction::Connect,
            &mut menu,
            Some(&mut opts)
        ));
        assert!(menu.connect_requested);

        assert!(apply_menu_action(
            MenuAction::Quit,
            &mut menu,
            Some(&mut opts)
        ));
    }

    #[test]
    fn format_connection_end_distinguishes_clean_disconnect_from_errors() {
        let (left_msg, left_err) = format_connection_end(&ConnectionEnd::Left);
        assert!(!left_err);
        assert!(left_msg.contains("СОЕДИНЕНИЕ ЗАКРЫТО"));

        let (fail_msg, fail_err) =
            format_connection_end(&ConnectionEnd::JoinFailed("connection refused".to_owned()));
        assert!(fail_err);
        assert!(fail_msg.contains("ОШИБКА ВХОДА"));
        assert!(fail_msg.contains("connection refused"));
    }
}
