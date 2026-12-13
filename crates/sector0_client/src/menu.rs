use std::net::{SocketAddr, ToSocketAddrs};

use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::prelude::*;
use mcrs_minecraft_client::config::MAX_VIEW_DISTANCE;
use mcrs_minecraft_client_options::{ClientOptions, VIEW_DISTANCE_DEFAULT};
use mcrs_minecraft_gui_screen::WorldShown;
use mcrs_minecraft_network::client::{ClientConnection, ConnectionEnded, JoinRequest};

use crate::tactical::radio_ew::Sector0ServerIp;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MenuFocusField {
    #[default]
    Server,
    Username,
}

#[derive(Resource, Debug, Clone)]
pub struct Sector0MenuState {
    pub server_input: String,
    pub username_input: String,
    pub focus: MenuFocusField,
    pub status_text: String,
    pub connect_requested: bool,
    pub visible: bool,
}

impl Default for Sector0MenuState {
    fn default() -> Self {
        Self {
            server_input: "127.0.0.1:25565".to_owned(),
            username_input: "Player375".to_owned(),
            focus: MenuFocusField::Server,
            status_text: "READY — ENTER SERVER ADDRESS AND PRESS CONNECT".to_owned(),
            connect_requested: false,
            visible: false,
        }
    }
}

#[derive(Component)]
struct MenuRoot;

#[derive(Component)]
struct MenuServerText;

#[derive(Component)]
struct MenuUserText;

#[derive(Component)]
struct MenuViewDistText;

#[derive(Component)]
struct MenuStatusText;

#[derive(Component, Clone, Copy)]
enum MenuButtonAction {
    FocusServer,
    FocusUser,
    ViewDistDelta(i16),
    SetViewDist(u8),
    Connect,
    Quit,
}

pub struct Sector0MenuPlugin {
    pub default_server: String,
    pub default_username: String,
}

impl Plugin for Sector0MenuPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Sector0MenuState {
            server_input: self.default_server.clone(),
            username_input: self.default_username.clone(),
            ..Default::default()
        })
        .add_systems(Startup, spawn_sector0_menu_ui)
        .add_systems(
            Update,
            (
                update_menu_visibility_and_disconnect,
                handle_menu_keyboard_input,
                handle_menu_buttons,
                process_connect_request,
                refresh_menu_labels,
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

#[allow(deprecated)]
fn spawn_sector0_menu_ui(mut commands: Commands) {
    let panel_bg = BackgroundColor(Color::srgba(0.11, 0.13, 0.09, 0.92));
    let border_col = BorderColor::all(Color::srgba(0.56, 0.60, 0.44, 0.95));
    let btn_bg = BackgroundColor(Color::srgba(0.18, 0.22, 0.14, 0.96));
    let field_bg = BackgroundColor(Color::srgba(0.07, 0.09, 0.06, 0.96));
    let cream = Color::srgb(0.93, 0.92, 0.84);
    let accent = Color::srgb(0.84, 0.88, 0.64);

    commands
        .spawn((
            MenuRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(28.0),
                top: Val::Px(28.0),
                width: Val::Px(420.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(8.0),
                padding: UiRect::all(Val::Px(14.0)),
                border: UiRect::all(Val::Px(2.0)),
                ..default()
            },
            panel_bg,
            border_col,
            GlobalZIndex(200),
            Visibility::Hidden,
        ))
        .with_children(|root| {
            root.spawn((
                Text::new("SECTOR-0 // MULTIPLAYER CONNECT"),
                TextFont::from_font_size(16.0),
                TextColor(accent),
            ));

            // Server address row
            root.spawn((
                Interaction::None,
                MenuButtonAction::FocusServer,
                Node {
                    width: Val::Percent(100.0),
                    padding: UiRect::axes(Val::Px(10.0), Val::Px(7.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    ..default()
                },
                field_bg,
                border_col,
            ))
            .with_children(|b| {
                b.spawn((
                    MenuServerText,
                    Text::new("SERVER: 127.0.0.1:25565"),
                    TextFont::from_font_size(14.0),
                    TextColor(cream),
                ));
            });

            // Username row
            root.spawn((
                Interaction::None,
                MenuButtonAction::FocusUser,
                Node {
                    width: Val::Percent(100.0),
                    padding: UiRect::axes(Val::Px(10.0), Val::Px(7.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    ..default()
                },
                field_bg,
                border_col,
            ))
            .with_children(|b| {
                b.spawn((
                    MenuUserText,
                    Text::new("CALLSIGN: Player375"),
                    TextFont::from_font_size(14.0),
                    TextColor(cream),
                ));
            });

            // Render distance row (supports 2..=96 including 50 chunks)
            root.spawn(Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(6.0),
                ..default()
            })
            .with_children(|row| {
                row.spawn((
                    MenuViewDistText,
                    Text::new("CHUNKS: 32"),
                    TextFont::from_font_size(14.0),
                    TextColor(cream),
                    Node {
                        flex_grow: 1.0,
                        ..default()
                    },
                ));
                for (label, act) in [
                    ("-", MenuButtonAction::ViewDistDelta(-2)),
                    ("+", MenuButtonAction::ViewDistDelta(2)),
                    ("12", MenuButtonAction::SetViewDist(12)),
                    ("32", MenuButtonAction::SetViewDist(32)),
                    ("50", MenuButtonAction::SetViewDist(50)),
                ] {
                    row.spawn((
                        Interaction::None,
                        act,
                        Node {
                            padding: UiRect::axes(Val::Px(8.0), Val::Px(5.0)),
                            border: UiRect::all(Val::Px(1.0)),
                            ..default()
                        },
                        btn_bg,
                        border_col,
                    ))
                    .with_children(|b| {
                        b.spawn((
                            Text::new(label),
                            TextFont::from_font_size(13.0),
                            TextColor(cream),
                        ));
                    });
                }
            });

            // Action buttons row
            root.spawn(Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(8.0),
                ..default()
            })
            .with_children(|row| {
                row.spawn((
                    Interaction::None,
                    MenuButtonAction::Connect,
                    Node {
                        flex_grow: 1.0,
                        justify_content: JustifyContent::Center,
                        padding: UiRect::axes(Val::Px(12.0), Val::Px(8.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.24, 0.34, 0.17, 0.98)),
                    border_col,
                ))
                .with_children(|b| {
                    b.spawn((
                        Text::new("CONNECT [ENTER]"),
                        TextFont::from_font_size(14.0),
                        TextColor(cream),
                    ));
                });

                row.spawn((
                    Interaction::None,
                    MenuButtonAction::Quit,
                    Node {
                        justify_content: JustifyContent::Center,
                        padding: UiRect::axes(Val::Px(12.0), Val::Px(8.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    btn_bg,
                    border_col,
                ))
                .with_children(|b| {
                    b.spawn((
                        Text::new("QUIT"),
                        TextFont::from_font_size(14.0),
                        TextColor(cream),
                    ));
                });
            });

            root.spawn((
                MenuStatusText,
                Text::new("READY"),
                TextFont::from_font_size(12.0),
                TextColor(Color::srgb(0.76, 0.80, 0.66)),
            ));
        });
}

fn update_menu_visibility_and_disconnect(
    world_shown: Option<Res<WorldShown>>,
    connections: Query<(), With<ClientConnection>>,
    mut ended: MessageReader<ConnectionEnded>,
    mut menu: ResMut<Sector0MenuState>,
    mut roots: Query<&mut Visibility, With<MenuRoot>>,
) {
    for ev in ended.read() {
        menu.status_text = format!("DISCONNECTED ({ev:?}) — READY TO RECONNECT");
    }
    let in_world = world_shown
        .as_deref()
        .is_some_and(|w| *w == WorldShown::Shown);
    let show = !in_world && connections.is_empty();
    menu.visible = show;
    for mut vis in &mut roots {
        *vis = if show {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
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

#[allow(deprecated)]
fn handle_menu_buttons(
    mut interactions: Query<(&Interaction, &MenuButtonAction), Changed<Interaction>>,
    mut menu: ResMut<Sector0MenuState>,
    mut options: Option<ResMut<ClientOptions>>,
    mut exit: MessageWriter<AppExit>,
) {
    if !menu.visible {
        return;
    }
    for (interaction, action) in &mut interactions {
        if *interaction != Interaction::Pressed {
            continue;
        }
        match *action {
            MenuButtonAction::FocusServer => menu.focus = MenuFocusField::Server,
            MenuButtonAction::FocusUser => menu.focus = MenuFocusField::Username,
            MenuButtonAction::ViewDistDelta(delta) => {
                if let Some(ref mut opts) = options {
                    let cur = i16::from(opts.view_distance.unwrap_or(VIEW_DISTANCE_DEFAULT));
                    let next = (cur + delta).clamp(2, i16::from(MAX_VIEW_DISTANCE)) as u8;
                    opts.view_distance = Some(next);
                }
            }
            MenuButtonAction::SetViewDist(val) => {
                if let Some(ref mut opts) = options {
                    opts.view_distance = Some(val.clamp(2, MAX_VIEW_DISTANCE));
                }
            }
            MenuButtonAction::Connect => {
                menu.connect_requested = true;
            }
            MenuButtonAction::Quit => {
                exit.write(AppExit::Success);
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
        menu.status_text = format!("INVALID ADDRESS: {}", menu.server_input);
        return;
    };
    let username = menu.username_input.trim().to_owned();
    if username.is_empty() {
        menu.status_text = "ENTER A CALLSIGN FIRST".to_owned();
        return;
    }
    let view_distance = options
        .as_deref()
        .and_then(|o| o.view_distance)
        .unwrap_or(VIEW_DISTANCE_DEFAULT)
        .clamp(2, MAX_VIEW_DISTANCE);
    server_ip.0 = addr.ip();
    menu.status_text = format!("CONNECTING TO {addr} ({view_distance} CHUNKS)...");
    joins.write(JoinRequest {
        server: addr,
        username,
        profile_id: None,
        view_distance,
    });
}

#[allow(clippy::type_complexity)]
fn refresh_menu_labels(
    menu: Res<Sector0MenuState>,
    options: Option<Res<ClientOptions>>,
    mut server_q: Query<
        &mut Text,
        (
            With<MenuServerText>,
            Without<MenuUserText>,
            Without<MenuViewDistText>,
            Without<MenuStatusText>,
        ),
    >,
    mut user_q: Query<
        &mut Text,
        (
            With<MenuUserText>,
            Without<MenuServerText>,
            Without<MenuViewDistText>,
            Without<MenuStatusText>,
        ),
    >,
    mut vd_q: Query<
        &mut Text,
        (
            With<MenuViewDistText>,
            Without<MenuServerText>,
            Without<MenuUserText>,
            Without<MenuStatusText>,
        ),
    >,
    mut status_q: Query<
        &mut Text,
        (
            With<MenuStatusText>,
            Without<MenuServerText>,
            Without<MenuUserText>,
            Without<MenuViewDistText>,
        ),
    >,
) {
    if !menu.visible {
        return;
    }
    let s_mark = if menu.focus == MenuFocusField::Server {
        "_"
    } else {
        ""
    };
    let u_mark = if menu.focus == MenuFocusField::Username {
        "_"
    } else {
        ""
    };
    for mut t in &mut server_q {
        t.0 = format!("SERVER: {}{}", menu.server_input, s_mark);
    }
    for mut t in &mut user_q {
        t.0 = format!("CALLSIGN: {}{}", menu.username_input, u_mark);
    }
    let vd = options
        .as_deref()
        .and_then(|o| o.view_distance)
        .unwrap_or(VIEW_DISTANCE_DEFAULT);
    for mut t in &mut vd_q {
        t.0 = format!("CHUNKS: {vd} (MAX {MAX_VIEW_DISTANCE})");
    }
    for mut t in &mut status_q {
        t.0.clone_from(&menu.status_text);
    }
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
}
