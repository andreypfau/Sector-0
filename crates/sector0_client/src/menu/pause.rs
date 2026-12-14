use super::*;
use mcrs_minecraft_client_gui::hud_visibility::HudVisibility;
use mcrs_minecraft_client_world::screen::Screen;
use mcrs_minecraft_gui_screen::ScreenStack;
use mcrs_minecraft_network::client::LeaveRequest;

#[derive(Component)]
pub(super) struct PauseScreen;

pub fn pause_layout(w: f32, h: f32) -> [MenuButton; 4] {
    let s = (h / 720.).min(w / 510.);
    let x = (w - 348. * s) * 0.5;
    let y = h * 0.5 - 72. * s;
    [
        (0., "ВЕРНУТЬСЯ В ИГРУ", MenuAction::Resume),
        (64., "НАСТРОЙКИ", MenuAction::Settings),
        (128., "СТАНДАРТНОЕ МЕНЮ", MenuAction::Advanced),
        (206., "ОТКЛЮЧИТЬСЯ", MenuAction::Disconnect),
    ]
    .map(|(dy, label, action)| MenuButton {
        rect: MenuRect::new(x, y + dy * s, 348. * s, 52. * s),
        label,
        action,
    })
}

// Tactical overlays and the native screen stack get first refusal on Escape.
// Opening a real ScreenEntry also lets the existing input systems suspend play.
#[allow(clippy::too_many_arguments)]
pub(super) fn open(
    mut commands: Commands,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    shown: Res<WorldShown>,
    screen: Res<Screen>,
    stack: Res<ScreenStack>,
    mut menu: ResMut<Sector0MenuState>,
    pauses: Query<(), (With<PauseScreen>, With<TopScreen>)>,
    mut cursors: Query<&mut CursorOptions, With<PrimaryWindow>>,
) {
    if !keys.just_pressed(KeyCode::Escape) || *shown != WorldShown::Shown {
        return;
    }
    if !pauses.is_empty() {
        keys.clear_just_pressed(KeyCode::Escape);
        if let Some(draft) = menu.settings.as_mut().filter(|d| d.binding_ptt) {
            draft.binding_ptt = false;
            return;
        }
        if menu.settings.take().is_none() {
            menu.pause_request = Some(MenuAction::Resume);
        }
        menu.hovered = None;
        return;
    }
    if *screen != Screen::None || !stack.is_empty() || keys.pressed(KeyCode::F3) {
        return;
    }
    keys.clear_just_pressed(KeyCode::Escape);
    commands.spawn((
        PauseScreen,
        ScreenEntry::default(),
        Backdrop::None,
        EscapeRule::Refuse,
        WorldPause::Pause,
    ));
    for mut cursor in &mut cursors {
        cursor.grab_mode = CursorGrabMode::None;
        cursor.visible = true;
    }
}

// Keep chat and the reticle out of the menu. Leave a HUD already hidden by
// the player's F1 preference or a vehicle alone.
pub(super) fn sync_hud(
    menu: Res<Sector0MenuState>,
    hud: Option<ResMut<HudVisibility>>,
    mut hidden_here: Local<bool>,
) {
    let Some(mut hud) = hud else { return };
    if menu.paused {
        if *hud == HudVisibility::Shown {
            *hidden_here = true;
            *hud = HudVisibility::Hidden;
        }
    } else if std::mem::take(&mut *hidden_here) {
        hud.set_if_neq(HudVisibility::Shown);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn finish(
    mut commands: Commands,
    mut menu: ResMut<Sector0MenuState>,
    pauses: Query<Entity, (With<PauseScreen>, With<TopScreen>)>,
    mut buttons: ResMut<ButtonInput<MouseButton>>,
    mut cursors: Query<&mut CursorOptions, With<PrimaryWindow>>,
    mut leave: MessageWriter<LeaveRequest>,
    stack: Res<ScreenStack>,
    mut native: Local<bool>,
) {
    // The native screen can be closed from a nested page or via Escape.
    // Only recapture after the entire stack we handed off to is gone.
    if *native && (!menu.was_in_world || stack.is_empty()) {
        *native = false;
        if menu.was_in_world {
            for mut cursor in &mut cursors {
                cursor.grab_mode = CursorGrabMode::Locked;
                cursor.visible = false;
            }
        }
    }
    let Some(action) = menu.pause_request.take() else {
        return;
    };
    let Ok(entity) = pauses.single() else {
        return;
    };
    buttons.reset_all();
    match action {
        MenuAction::Resume => {
            for mut cursor in &mut cursors {
                cursor.grab_mode = CursorGrabMode::Locked;
                cursor.visible = false;
            }
        }
        MenuAction::Advanced => {
            *native = true;
            mcrs_minecraft_client_gui::open_start_pause::open_start_pause(commands.reborrow());
        }
        MenuAction::Disconnect => {
            leave.write(LeaveRequest);
            return;
        }
        _ => return,
    }
    menu.paused = false;
    menu.hovered = None;
    commands.entity(entity).try_despawn();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paused_settings_return_without_a_new_connection() {
        let mut menu = Sector0MenuState {
            paused: true,
            ..Default::default()
        };
        let mut options = ClientOptions::default();
        for action in [
            MenuAction::Settings,
            MenuAction::Adjust(Setting::Fov, 1),
            MenuAction::Apply,
        ] {
            apply_menu_action(action, &mut menu, Some(&mut options));
        }
        assert!(menu.paused && menu.settings.is_none());
        assert!(!menu.connect_requested && menu.pause_request.is_none());
        assert_eq!(options.fov, ClientOptions::default().fov + 1);
    }
}
