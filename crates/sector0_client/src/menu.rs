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
        if self.quit_btn.contains(px, py) {
            return Some(MenuAction::Quit);
        }
        None
    }
}

/// Shared physical-pixel layout used 1:1 by both `hud_2d` rendering and `menu` pointer hit-testing.
#[must_use]
pub fn build_menu_layout(w: f32, h: f32) -> MenuLayout {
    let pw = 548.0_f32.min((w - 32.0).max(320.0));
    let ph = 352.0_f32.min((h - 32.0).max(280.0));
    let ox = ((w - pw) * 0.5).max(8.0);
    let oy = ((h - ph) * 0.5).max(8.0);
    let inner_x = ox + 22.0;
    let inner_w = pw - 44.0;

    let server_field = MenuRect::new(inner_x, oy + 58.0, inner_w, 40.0);
    let username_field = MenuRect::new(inner_x, oy + 108.0, inner_w, 40.0);
    let chunks_row = MenuRect::new(inner_x, oy + 158.0, inner_w, 38.0);

    // Five compact chunk buttons aligned to the right side of the chunks row.
    let btn_specs: [(&'static str, f32, MenuAction); 5] = [
        ("-", 34.0, MenuAction::ViewDistDelta(-2)),
        ("+", 34.0, MenuAction::ViewDistDelta(2)),
        ("12", 42.0, MenuAction::SetViewDist(12)),
        ("32", 42.0, MenuAction::SetViewDist(32)),
        ("50", 42.0, MenuAction::SetViewDist(50)),
    ];
    let gap = 6.0_f32;
    let total_btns_w: f32 =
        btn_specs.iter().map(|(_, bw, _)| *bw).sum::<f32>() + gap * (btn_specs.len() - 1) as f32;
    let mut bx = chunks_row.x + chunks_row.w - total_btns_w - 6.0;
    let by = chunks_row.y + 5.0;
    let bh = chunks_row.h - 10.0;
    let mut chunk_buttons = [MenuButton {
        rect: MenuRect::new(0.0, 0.0, 0.0, 0.0),
        label: "",
        action: MenuAction::Connect,
    }; 5];
    for (slot, (label, bw, action)) in chunk_buttons.iter_mut().zip(btn_specs) {
        *slot = MenuButton {
            rect: MenuRect::new(bx, by, bw, bh),
            label,
            action,
        };
        bx += bw + gap;
    }

    let action_y = oy + 208.0;
    let action_h = 42.0;
    let quit_w = 120.0_f32.min(inner_w * 0.28);
    let connect_w = inner_w - quit_w - 10.0;
    let connect_btn = MenuRect::new(inner_x, action_y, connect_w, action_h);
    let quit_btn = MenuRect::new(inner_x + connect_w + 10.0, action_y, quit_w, action_h);

    let status_box = MenuRect::new(inner_x, oy + 262.0, inner_w, 48.0);

    MenuLayout {
        panel: MenuRect::new(ox, oy, pw, ph),
        server_field,
        username_field,
        chunks_row,
        chunk_buttons,
        connect_btn,
        quit_btn,
        status_box,
    }
}

#[derive(Resource, Debug, Clone)]
pub struct Sector0MenuState {
    pub server_input: String,
    pub username_input: String,
    pub focus: MenuFocusField,
    pub status_text: String,
    pub status_is_error: bool,
    pub connecting: bool,
    pub connect_requested: bool,
    pub visible: bool,
    pub hovered: Option<MenuAction>,
    pub auto_connect_pending: bool,
    was_in_world: bool,
}

impl Default for Sector0MenuState {
    fn default() -> Self {
        Self {
            server_input: "127.0.0.1:25565".to_owned(),
            username_input: "Player375".to_owned(),
            focus: MenuFocusField::Server,
            status_text: "READY — ENTER SERVER ADDRESS AND PRESS CONNECT".to_owned(),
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

/// Native `mcrs_minecraft_gui_screen` stack entry that owns the title screen backdrop (`Panorama`)
/// without spawning vanilla `TitleScreen` widgets or fighting `mcrs`'s `DebugScreenPlugin` Bevy-UI gate.
#[derive(Component)]
struct Sector0TitleScreen;

pub struct Sector0MenuPlugin {
    pub default_server: String,
    pub default_username: String,
    pub auto_connect: bool,
}

impl Plugin for Sector0MenuPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Sector0MenuState {
            server_input: self.default_server.clone(),
            username_input: self.default_username.clone(),
            auto_connect_pending: self.auto_connect,
            ..Default::default()
        })
        .add_systems(
            Update,
            (
                update_menu_visibility_and_disconnect,
                handle_menu_pointer_input,
                handle_menu_keyboard_input,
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
        ConnectionEnd::Left => ("DISCONNECTED — READY TO RECONNECT".to_owned(), false),
        ConnectionEnd::JoinFailed(msg) => (format!("CONNECT FAILED: {msg}"), true),
        ConnectionEnd::Lost(msg) => (format!("CONNECTION LOST: {msg}"), true),
        ConnectionEnd::Kicked(_) => ("KICKED BY SERVER — READY TO RECONNECT".to_owned(), true),
        other => (format!("DISCONNECTED ({other:?})"), true),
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
                Backdrop::Panorama,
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
    if !menu.visible {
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
    let layout = build_menu_layout(w, h);
    menu.hovered = cursor_px.and_then(|pos| layout.hit_test(pos.x, pos.y));

    if buttons.just_pressed(MouseButton::Left)
        && let Some(action) = menu.hovered
        && apply_menu_action(action, &mut menu, options.as_deref_mut())
    {
        exit.write(AppExit::Success);
    }
}

fn handle_menu_keyboard_input(
    mut key_events: MessageReader<KeyboardInput>,
    keys: Res<ButtonInput<KeyCode>>,
    mut menu: ResMut<Sector0MenuState>,
) {
    if !menu.visible {
        key_events.clear();
        return;
    }
    if keys.just_pressed(KeyCode::Tab) {
        menu.focus = match menu.focus {
            MenuFocusField::Server => MenuFocusField::Username,
            MenuFocusField::Username => MenuFocusField::Server,
        };
    }
    if keys.just_pressed(KeyCode::Enter) || keys.just_pressed(KeyCode::NumpadEnter) {
        menu.connect_requested = true;
        key_events.clear();
        return;
    }
    let ctrl_held = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
    if keys.just_pressed(KeyCode::Delete) || (ctrl_held && keys.just_pressed(KeyCode::Backspace)) {
        match menu.focus {
            MenuFocusField::Server => menu.server_input.clear(),
            MenuFocusField::Username => menu.username_input.clear(),
        }
        key_events.clear();
        return;
    }
    for ev in key_events.read() {
        if !ev.state.is_pressed() {
            continue;
        }
        let target = match menu.focus {
            MenuFocusField::Server => &mut menu.server_input,
            MenuFocusField::Username => &mut menu.username_input,
        };
        match &ev.logical_key {
            Key::Backspace => {
                target.pop();
            }
            Key::Character(text) => {
                for ch in text.chars() {
                    if !ch.is_control() && target.len() < 48 {
                        target.push(ch);
                    }
                }
            }
            _ => {}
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
        menu.status_text = format!("INVALID ADDRESS: {}", menu.server_input);
        return;
    };
    let username = menu.username_input.trim().to_owned();
    if username.is_empty() {
        menu.connecting = false;
        menu.status_is_error = true;
        menu.status_text = "ENTER A CALLSIGN FIRST".to_owned();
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
    menu.status_text = format!("CONNECTING TO {addr} ({view_distance} CHUNKS)...");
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
        assert!(left_msg.contains("READY TO RECONNECT"));

        let (fail_msg, fail_err) =
            format_connection_end(&ConnectionEnd::JoinFailed("connection refused".to_owned()));
        assert!(fail_err);
        assert!(fail_msg.contains("CONNECT FAILED"));
        assert!(fail_msg.contains("connection refused"));
    }
}
