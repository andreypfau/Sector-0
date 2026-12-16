//! Native Sector-0 tactical gear dock (`СНАРЯЖЕНИЕ`) embedded directly into the
//! Survival (`E`) and Creative (`E`) inventory screens on `GuiLayer(GuiBand::Screen, 2)`.
//!
//! Renders strictly to the right of the inventory window (never overlapping the left
//! `SECTOR-0` tab strip) and below `ContainerLayer (3)` / `CreativeLayer (4)` so carried
//! items render on top of the gear slots while hover tooltips render on `TooltipLayer`.

use bevy::ecs::system::SystemParam;
use bevy::input::mouse::MouseButtonInput;
use bevy::prelude::*;
use mcrs_minecraft_client_gui::click_state::InventoryClickSystems;
use mcrs_minecraft_client_gui::container_screen::ContainerScreen;
use mcrs_minecraft_client_gui::creative_screen_plugin::CreativeContentSystems;
use mcrs_minecraft_client_gui::creative_screen_state::CreativeScreenState;
use mcrs_minecraft_client_gui::creative_tab_content::CreativeTabContent;
use mcrs_minecraft_client_world::joined_game::JoinedGame;
use mcrs_minecraft_client_world::player::Player;
use mcrs_minecraft_engine_item::Slots;
use mcrs_minecraft_font::{Font as GuiFont, Span};
use mcrs_minecraft_game_mode::{Abilities, GameMode, PlayerGameMode};
use mcrs_minecraft_gui_primitives::{ItemIcons, Tooltip, draw_str_without_shadow, point};
use mcrs_minecraft_gui_scene::{
    GuiBand, GuiLayer, GuiPhase, GuiPointer, GuiQuad, GuiSize, spawn_layer,
};
use mcrs_minecraft_gui_screen::{ScreenEntry, ShowsFigure, TopScreen};
use mcrs_minecraft_inventory_client::CreativeScreen;
use mcrs_minecraft_item_component::{Builtin, CustomData, PatchEntry};
use mcrs_minecraft_item_icon::Overlays;
use mcrs_minecraft_menu_geometry::{CreativeGeometry, CreativeTabKind, MenuGeometry};
use mcrs_minecraft_network::client::ClientConnection;
use mcrs_minecraft_player_holders::PlayerHolders;
use sector0_medical::armor_hook::{
    GEAR_ID_BACKPACK_ASSAULT_SMALL, GEAR_ID_BACKPACK_RAID_LARGE, GEAR_ID_BACKPACK_TACTICAL_MED,
    GEAR_ID_HELMET_6B47, GEAR_ID_HELMET_OPSCORE_FAST, GEAR_ID_PLATE_CERAMIC_4,
    GEAR_ID_PLATE_STEEL_5, GEAR_ID_PLATE_UHMWPE_3, GEAR_ID_VEST_6B45, GEAR_ID_VEST_JPC_AVS,
    GearItemKind, lookup_gear_spec,
};
use sector0_protocol::ClientMessage;
use sector0_protocol::messages::{
    GEAR_ACTION_EQUIP_BACKPACK, GEAR_ACTION_EQUIP_HELMET, GEAR_ACTION_EQUIP_VEST,
    GEAR_ACTION_OPEN_BACKPACK, GEAR_ACTION_REMOVE_BACK_PLATE, GEAR_ACTION_REMOVE_FRONT_PLATE,
    GEAR_ACTION_SWAP_BACK_PLATE, GEAR_ACTION_SWAP_FRONT_PLATE, GEAR_ACTION_TOGGLE_NVG,
    GEAR_ACTION_UNEQUIP_BACKPACK, GEAR_ACTION_UNEQUIP_HELMET, GEAR_ACTION_UNEQUIP_VEST,
    GEAR_FLAG_CREATIVE_CURSOR_ITEM, GEAR_FLAG_NVG_ACTIVE, GEAR_PARAM_CURSOR_SLOT,
    GearActionRequestMsg, PlayerGearSyncMsg,
};

use crate::audio::PlaySoundRequest;
use crate::infantry::state::{InfantryControlState, ToastIcon, ToastKind};
use crate::protocol_bridge::{Sector0ClientWorldState, send_sector0_client_message};
use crate::tactical::gear_ui::{
    GearUiState, active_local_gear, backpack_zip_sound, gear_armor_class_badge,
    gear_display_name_ru, gear_row_sound_for_item, pick_best_gear_slot,
    read_gear_durability_from_custom_data,
};

const SLOT_LABELS: [&str; 5] = ["ШЛЕМ", "ЖИЛЕТ", "ПЛИТА П.", "ПЛИТА З.", "РЮКЗАК"];
const SLOT_KINDS: [GearItemKind; 5] = [
    GearItemKind::Helmet,
    GearItemKind::Vest,
    GearItemKind::Plate,
    GearItemKind::Plate,
    GearItemKind::Backpack,
];
const SLOT_EQUIP_ACTIONS: [u8; 5] = [
    GEAR_ACTION_EQUIP_HELMET,
    GEAR_ACTION_EQUIP_VEST,
    GEAR_ACTION_SWAP_FRONT_PLATE,
    GEAR_ACTION_SWAP_BACK_PLATE,
    GEAR_ACTION_EQUIP_BACKPACK,
];
const SLOT_UNEQUIP_ACTIONS: [u8; 5] = [
    GEAR_ACTION_UNEQUIP_HELMET,
    GEAR_ACTION_UNEQUIP_VEST,
    GEAR_ACTION_REMOVE_FRONT_PLATE,
    GEAR_ACTION_REMOVE_BACK_PLATE,
    GEAR_ACTION_UNEQUIP_BACKPACK,
];

/// Registers the right-hand `СНАРЯЖЕНИЕ` dock on Survival (`E`) and Creative (`E`) inventory screens.
pub struct Sector0InventoryGearPlugin;

impl Plugin for Sector0InventoryGearPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn_layer::<GearDockLayer>)
            .add_systems(
                Update,
                handle_gear_dock_clicks
                    .after(CreativeContentSystems)
                    .before(InventoryClickSystems)
                    .run_if(
                        any_match_filter::<(With<ContainerScreen>, With<TopScreen>)>
                            .or_else(any_match_filter::<(With<CreativeScreen>, With<TopScreen>)>),
                    ),
            )
            .add_systems(
                PostUpdate,
                draw_gear_dock.in_set(GuiPhase::Draw).run_if(
                    any_with_component::<ContainerScreen>
                        .or_else(any_component_removed::<ContainerScreen>)
                        .or_else(any_with_component::<CreativeScreen>)
                        .or_else(any_component_removed::<CreativeScreen>),
                ),
            );
    }
}

#[derive(Component, Default)]
#[require(GuiLayer = GuiLayer::new(GuiBand::Screen, 2), Tooltip)]
struct GearDockLayer;

/// Pure GUI-coordinate geometry for the right-hand `СНАРЯЖЕНИЕ` dock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GearDockLayout {
    pub panel: IRect,
    pub title_pos: IVec2,
    pub slot_rows: [IRect; 5],
    pub slot_boxes: [IRect; 5],
    pub weight_pos: IVec2,
    pub btn_nvg: IRect,
    pub btn_backpack: IRect,
}

/// Computes the right-hand `СНАРЯЖЕНИЕ` dock geometry beside the Survival or Creative inventory window.
/// Never overlaps the inventory window or the left-hand `SECTOR-0` creative tab strip.
#[must_use]
pub fn compute_gear_dock_layout(size: GuiSize, is_creative: bool) -> GearDockLayout {
    let (win, win_w, win_h) = if is_creative {
        (
            point(CreativeGeometry::window(size.width, size.height)),
            CreativeGeometry::WIDTH,
            CreativeGeometry::HEIGHT,
        )
    } else {
        (
            point(MenuGeometry::INVENTORY.window(size.width, size.height)),
            MenuGeometry::INVENTORY.width(),
            MenuGeometry::INVENTORY.height(),
        )
    };
    let x = win.x + win_w + 4;
    let w = 100.min((size.width - x - 2).max(0));
    let y = win.y;
    let h = win_h;
    let panel = IRect::from_corners(IVec2::new(x, y), IVec2::new(x + w, y + h));

    let pad_x = 3;
    let header_h = 13;
    let footer_h = 26;
    let rows_avail_h = (h - header_h - footer_h).max(95);
    let row_step = (rows_avail_h / 5).clamp(18, 24);
    let row_h = (row_step - 1).max(18);
    let rows_top = y + header_h;

    let mut slot_rows = [IRect::new(0, 0, 0, 0); 5];
    let mut slot_boxes = [IRect::new(0, 0, 0, 0); 5];
    let inner_x0 = x + pad_x;
    let inner_x1 = (x + w - pad_x).max(inner_x0);
    for idx in 0..5 {
        let ry = rows_top + idx as i32 * row_step;
        let row = IRect::from_corners(IVec2::new(inner_x0, ry), IVec2::new(inner_x1, ry + row_h));
        let box_y = ry + ((row_h - 18) / 2).max(0);
        let box_x1 = (inner_x0 + 18).min(inner_x1);
        slot_rows[idx] = row;
        slot_boxes[idx] =
            IRect::from_corners(IVec2::new(inner_x0, box_y), IVec2::new(box_x1, box_y + 18));
    }

    let btn_h = if h >= 160 { 15 } else { 13 };
    let btn_y1 = y + h - 3;
    let btn_y0 = btn_y1 - btn_h;
    let weight_pos = IVec2::new(inner_x0, (btn_y0 - 10).max(rows_top + 5 * row_step + 1));

    let inner_w = (inner_x1 - inner_x0).max(0);
    let gap = 2;
    let nvg_w = 32.min((inner_w - gap).max(0) / 2).max(0);
    let btn_nvg = IRect::from_corners(
        IVec2::new(inner_x0, btn_y0),
        IVec2::new(inner_x0 + nvg_w, btn_y1),
    );
    let bp_x0 = (inner_x0 + nvg_w + gap).min(inner_x1);
    let btn_backpack =
        IRect::from_corners(IVec2::new(bp_x0, btn_y0), IVec2::new(inner_x1, btn_y1));

    GearDockLayout {
        panel,
        title_pos: IVec2::new(inner_x0 + 1, y + 3),
        slot_rows,
        slot_boxes,
        weight_pos,
        btn_nvg,
        btn_backpack,
    }
}

/// Maps a canonical Sector-0 gear item ID to the server's `creative_gear_id_from_index` wire tag (`0..=9`).
#[must_use]
pub fn creative_gear_index_from_id(item_id: &str) -> Option<u8> {
    match item_id {
        GEAR_ID_HELMET_6B47 => Some(0),
        GEAR_ID_HELMET_OPSCORE_FAST => Some(1),
        GEAR_ID_VEST_6B45 => Some(2),
        GEAR_ID_VEST_JPC_AVS => Some(3),
        GEAR_ID_PLATE_UHMWPE_3 => Some(4),
        GEAR_ID_PLATE_CERAMIC_4 => Some(5),
        GEAR_ID_PLATE_STEEL_5 => Some(6),
        GEAR_ID_BACKPACK_ASSAULT_SMALL => Some(7),
        GEAR_ID_BACKPACK_TACTICAL_MED => Some(8),
        GEAR_ID_BACKPACK_RAID_LARGE => Some(9),
        _ => None,
    }
}

/// Selects the target plate swap action for `Shift+LMB` quick-equip on a plate in inventory:
/// fills an empty front or back pocket first, otherwise replaces whichever plate is more damaged.
#[must_use]
pub fn pick_quick_swap_plate_action(gear: &PlayerGearSyncMsg) -> u8 {
    if gear.front_plate_id.is_empty() {
        GEAR_ACTION_SWAP_FRONT_PLATE
    } else if gear.back_plate_id.is_empty() {
        GEAR_ACTION_SWAP_BACK_PLATE
    } else if gear.front_plate_dur_q <= gear.back_plate_dur_q {
        GEAR_ACTION_SWAP_FRONT_PLATE
    } else {
        GEAR_ACTION_SWAP_BACK_PLATE
    }
}

fn slot_equipped_info(gear: Option<&PlayerGearSyncMsg>, row: usize) -> (&str, u8) {
    let Some(g) = gear else {
        return ("", 0);
    };
    match row {
        0 => (g.helmet_id.as_str(), g.helmet_dur_q),
        1 => (g.vest_id.as_str(), g.vest_dur_q),
        2 => (g.front_plate_id.as_str(), g.front_plate_dur_q),
        3 => (g.back_plate_id.as_str(), g.back_plate_dur_q),
        4 => (g.backpack_id.as_str(), 255),
        _ => ("", 0),
    }
}

fn hovered_player_inventory_slot(
    size: GuiSize,
    ptr: IVec2,
    is_creative: bool,
    creative_tab_kind: Option<CreativeTabKind>,
) -> Option<u8> {
    if is_creative {
        let win = point(CreativeGeometry::window(size.width, size.height));
        let local = ptr - win;
        let kind = creative_tab_kind.unwrap_or(CreativeTabKind::Items);
        if kind == CreativeTabKind::SurvivalInventory {
            for menu_idx in 9u16..=44 {
                if let Some(corner) = CreativeGeometry::inventory_entry(menu_idx).map(point) {
                    let rect = IRect::from_corners(corner, corner + IVec2::splat(16));
                    if rect.contains(local) {
                        return Some(if menu_idx >= 36 {
                            (menu_idx - 36) as u8
                        } else {
                            menu_idx as u8
                        });
                    }
                }
            }
        } else {
            for col in 0u16..9 {
                if let Some(corner) = CreativeGeometry::hotbar_slot(col).map(point) {
                    let rect = IRect::from_corners(corner, corner + IVec2::splat(16));
                    if rect.contains(local) {
                        return Some(col as u8);
                    }
                }
            }
        }
        None
    } else {
        let win = point(MenuGeometry::INVENTORY.window(size.width, size.height));
        let local = ptr - win;
        for menu_idx in 9u16..=44 {
            if let Some(corner) = MenuGeometry::INVENTORY.entry(menu_idx).map(point) {
                let rect = IRect::from_corners(corner, corner + IVec2::splat(16));
                if rect.contains(local) {
                    return Some(if menu_idx >= 36 {
                        (menu_idx - 36) as u8
                    } else {
                        menu_idx as u8
                    });
                }
            }
        }
        None
    }
}

fn drain_left_mouse_clicks(mouse: &mut Messages<MouseButtonInput>) {
    let other: Vec<_> = mouse
        .drain()
        .filter(|e| e.button != MouseButton::Left)
        .collect();
    mouse.write_batch(other);
}

#[derive(SystemParam)]
struct GearDockClickQueries<'w, 's> {
    survival_top: Query<'w, 's, (Entity, &'static ShowsFigure), (With<ContainerScreen>, With<TopScreen>)>,
    creative_top: Query<'w, 's, Entity, (With<CreativeScreen>, With<TopScreen>)>,
    joined: Query<'w, 's, &'static JoinedGame>,
    player: Query<
        'w,
        's,
        (
            &'static Slots,
            &'static PlayerHolders,
            Option<&'static Abilities>,
            Option<&'static PlayerGameMode>,
        ),
        With<Player>,
    >,
    holder_slots: Query<'w, 's, &'static Slots, Without<Player>>,
    custom_data: Query<'w, 's, &'static CustomData>,
    connections: Query<'w, 's, &'static mut ClientConnection>,
}

#[derive(SystemParam)]
struct GearDockClickState<'w> {
    size: Res<'w, GuiSize>,
    pointer: Res<'w, GuiPointer>,
    keys: Res<'w, ButtonInput<KeyCode>>,
    buttons: Res<'w, ButtonInput<MouseButton>>,
    mouse: ResMut<'w, Messages<MouseButtonInput>>,
    creative_state: Option<Res<'w, CreativeScreenState>>,
    world_state: Option<Res<'w, Sector0ClientWorldState>>,
    gear_ui: Option<ResMut<'w, GearUiState>>,
    inf: Option<ResMut<'w, InfantryControlState>>,
    sound_requests: MessageWriter<'w, PlaySoundRequest>,
}

fn handle_gear_dock_clicks(
    mut q: GearDockClickQueries,
    mut st: GearDockClickState,
    mut commands: Commands,
) {
    if !st.buttons.just_pressed(MouseButton::Left) {
        return;
    }
    let active_screen: Option<(Entity, bool)> = if let Some(ent) = q.creative_top.iter().next() {
        Some((ent, true))
    } else {
        q.survival_top
            .iter()
            .next()
            .and_then(|(ent, fig)| fig.0.is_some().then_some((ent, false)))
    };
    let Some((screen_ent, is_creative_screen)) = active_screen else {
        return;
    };

    let ptr = point(st.pointer.point());
    let layout = compute_gear_dock_layout(*st.size, is_creative_screen);
    let local_id = q
        .joined
        .iter()
        .next()
        .and_then(|j| u32::try_from(j.player_id).ok());
    let local_gear: Option<PlayerGearSyncMsg> = st
        .world_state
        .as_deref()
        .zip(st.gear_ui.as_deref())
        .and_then(|(ws, gui)| active_local_gear(ws, gui, local_id).cloned());
    let has_vest = local_gear.as_ref().is_some_and(|g| !g.vest_id.is_empty());

    let shift = st.keys.pressed(KeyCode::ShiftLeft) || st.keys.pressed(KeyCode::ShiftRight);
    let player_info = q.player.iter().next();
    let is_creative_mode = is_creative_screen
        || player_info.is_some_and(|(_, _, ab, gm)| {
            ab.is_some_and(|a| a.instant_build)
                || gm.is_some_and(|m| m.0 == GameMode::Creative)
        });
    let cursor_ent = player_info.and_then(|(_, holders, _, _)| {
        q.holder_slots
            .get(holders.cursor)
            .ok()
            .and_then(|s| s.get(0))
    });
    let cursor_item_id: Option<String> = cursor_ent.and_then(|ent| {
        q.custom_data
            .get(ent)
            .ok()
            .and_then(|cd| cd.0.get_string("sector0_item_id"))
            .map(str::to_owned)
    });

    // 1. Shift+LMB quick-equip / quick-swap on an armor, plate, or backpack item inside slots 0..35.
    if shift && cursor_ent.is_none() && !layout.panel.contains(ptr) {
        let tab_kind = st
            .creative_state
            .as_deref()
            .map(|cs| cs.selected_tab().kind);
        if let Some(inv_slot) =
            hovered_player_inventory_slot(*st.size, ptr, is_creative_screen, tab_kind)
            && let Some((slots, _, _, _)) = player_info
            && let Some(item_ent) = slots.get(usize::from(inv_slot))
            && let Ok(cd) = q.custom_data.get(item_ent)
            && let Some(item_id) = cd.0.get_string("sector0_item_id")
            && let Some(spec) = lookup_gear_spec(item_id)
        {
            drain_left_mouse_clicks(&mut st.mouse);
            let (action_kind, sound_row) = match spec.kind {
                GearItemKind::Helmet => (GEAR_ACTION_EQUIP_HELMET, 0usize),
                GearItemKind::Vest => (GEAR_ACTION_EQUIP_VEST, 1usize),
                GearItemKind::Backpack => (GEAR_ACTION_EQUIP_BACKPACK, 4usize),
                GearItemKind::Plate => {
                    if !has_vest {
                        if let Some(ref mut inf) = st.inf {
                            inf.push_toast(
                                "СНАЧАЛА НАДЕНЬТЕ БРОНЕЖИЛЕТ",
                                [0.98, 0.72, 0.28, 1.0],
                                ToastKind::Warning,
                                ToastIcon::Warning,
                            );
                        }
                        return;
                    }
                    let act = local_gear
                        .as_ref()
                        .map_or(GEAR_ACTION_SWAP_FRONT_PLATE, pick_quick_swap_plate_action);
                    let row = if act == GEAR_ACTION_SWAP_BACK_PLATE {
                        3usize
                    } else {
                        2usize
                    };
                    (act, row)
                }
            };
            if let Some(mut conn) = q.connections.iter_mut().next() {
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::GearActionRequest(GearActionRequestMsg {
                        action_kind,
                        param_a: inv_slot,
                        param_b: 0,
                        flags: 0,
                    }),
                );
            }
            let seq = st
                .gear_ui
                .as_deref_mut()
                .map_or(0, GearUiState::next_sound_seq);
            st.sound_requests.write(PlaySoundRequest {
                relative_path: gear_row_sound_for_item(sound_row, true, item_id, seq).to_owned(),
            });
            return;
        }
        return;
    }

    if !layout.panel.contains(ptr) {
        return;
    }

    // Consume every left click inside the right-hand gear dock so mcrs never treats it as an
    // outside-window click and drops the carried item into the world.
    drain_left_mouse_clicks(&mut st.mouse);

    // 2. Compact `[ПНВ]` toggle button.
    if layout.btn_nvg.contains(ptr) {
        if let Some(mut conn) = q.connections.iter_mut().next() {
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::GearActionRequest(GearActionRequestMsg {
                    action_kind: GEAR_ACTION_TOGGLE_NVG,
                    param_a: 0,
                    param_b: 0,
                    flags: 0,
                }),
            );
        }
        let seq = st
            .gear_ui
            .as_deref_mut()
            .map_or(0, GearUiState::next_sound_seq);
        st.sound_requests.write(PlaySoundRequest {
            relative_path: gear_row_sound_for_item(5, true, "", seq).to_owned(),
        });
        return;
    }

    // 3. Compact `[B] РЮКЗАК` button: close `E` screen and open 36-slot Backpack modal cleanly.
    if layout.btn_backpack.contains(ptr) {
        if let Some(mut conn) = q.connections.iter_mut().next() {
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::GearActionRequest(GearActionRequestMsg {
                    action_kind: GEAR_ACTION_OPEN_BACKPACK,
                    param_a: 0,
                    param_b: 0,
                    flags: 0,
                }),
            );
        }
        let seq = st
            .gear_ui
            .as_deref_mut()
            .map_or(0, GearUiState::next_sound_seq);
        st.sound_requests.write(PlaySoundRequest {
            relative_path: backpack_zip_sound(true, seq).to_owned(),
        });
        if let Some(ref mut gui) = st.gear_ui {
            gui.pending_open_backpack = true;
        }
        commands.entity(screen_ent).try_remove::<ScreenEntry>();
        return;
    }

    // 4. Click on one of the 5 gear slots (`ШЛЕМ`, `ЖИЛЕТ`, `ПЛИТА П.`, `ПЛИТА З.`, `РЮКЗАК`).
    let Some(row) = layout.slot_rows.iter().position(|r| r.contains(ptr)) else {
        return;
    };
    let expected_kind = SLOT_KINDS[row];
    let equip_action = SLOT_EQUIP_ACTIONS[row];
    let unequip_action = SLOT_UNEQUIP_ACTIONS[row];
    let (equipped_id, _) = slot_equipped_info(local_gear.as_ref(), row);

    if let Some(held_ent) = cursor_ent {
        // Holding an item on cursor -> equip if compatible!
        let Some(ref item_id) = cursor_item_id else {
            if let Some(ref mut inf) = st.inf {
                inf.push_toast(
                    "НЕПОДХОДЯЩИЙ ТИП СНАРЯЖЕНИЯ",
                    [0.98, 0.72, 0.28, 1.0],
                    ToastKind::Warning,
                    ToastIcon::Warning,
                );
            }
            return;
        };
        if lookup_gear_spec(item_id).is_none_or(|sp| sp.kind != expected_kind) {
            if let Some(ref mut inf) = st.inf {
                inf.push_toast(
                    "НЕПОДХОДЯЩИЙ ТИП СНАРЯЖЕНИЯ",
                    [0.98, 0.72, 0.28, 1.0],
                    ToastKind::Warning,
                    ToastIcon::Warning,
                );
            }
            return;
        }
        if matches!(row, 2 | 3) && !has_vest {
            if let Some(ref mut inf) = st.inf {
                inf.push_toast(
                    "СНАЧАЛА НАДЕНЬТЕ БРОНЕЖИЛЕТ",
                    [0.98, 0.72, 0.28, 1.0],
                    ToastKind::Warning,
                    ToastIcon::Warning,
                );
            }
            return;
        }
        let (param_b, flags, clear_local_cursor) = if is_creative_mode
            && let Some(cidx) = creative_gear_index_from_id(item_id)
        {
            (cidx, GEAR_FLAG_CREATIVE_CURSOR_ITEM, true)
        } else {
            (0, 0, false)
        };
        if let Some(mut conn) = q.connections.iter_mut().next() {
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::GearActionRequest(GearActionRequestMsg {
                    action_kind: equip_action,
                    param_a: GEAR_PARAM_CURSOR_SLOT,
                    param_b,
                    flags,
                }),
            );
        }
        if clear_local_cursor {
            commands.entity(held_ent).try_despawn();
        }
        let seq = st
            .gear_ui
            .as_deref_mut()
            .map_or(0, GearUiState::next_sound_seq);
        st.sound_requests.write(PlaySoundRequest {
            relative_path: gear_row_sound_for_item(row, true, item_id, seq).to_owned(),
        });
        return;
    }

    // Empty cursor + occupied slot -> unequip!
    if !equipped_id.is_empty() {
        if let Some(mut conn) = q.connections.iter_mut().next() {
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::GearActionRequest(GearActionRequestMsg {
                    action_kind: unequip_action,
                    param_a: 0,
                    param_b: 0,
                    flags: 0,
                }),
            );
        }
        let seq = st
            .gear_ui
            .as_deref_mut()
            .map_or(0, GearUiState::next_sound_seq);
        st.sound_requests.write(PlaySoundRequest {
            relative_path: gear_row_sound_for_item(row, false, equipped_id, seq).to_owned(),
        });
        return;
    }

    // Empty cursor + empty slot -> auto-find highest-durability compatible item across slots 0..35!
    if matches!(row, 2 | 3) && !has_vest {
        if let Some(ref mut inf) = st.inf {
            inf.push_toast(
                "СНАЧАЛА НАДЕНЬТЕ БРОНЕЖИЛЕТ",
                [0.98, 0.72, 0.28, 1.0],
                ToastKind::Warning,
                ToastIcon::Warning,
            );
        }
        return;
    }
    let best = player_info.and_then(|(slots, _, _, _)| {
        let mut candidates: Vec<(u8, &str, f32)> = Vec::new();
        for idx in 0..36usize {
            let Some(ent) = slots.get(idx) else {
                continue;
            };
            let Ok(cd) = q.custom_data.get(ent) else {
                continue;
            };
            let Some(item_id) = cd.0.get_string("sector0_item_id") else {
                continue;
            };
            let Some(spec) = lookup_gear_spec(item_id) else {
                continue;
            };
            let dur = read_gear_durability_from_custom_data(cd, spec.max_durability);
            candidates.push((idx as u8, item_id, dur));
        }
        pick_best_gear_slot(&candidates, expected_kind, None)
    });
    if let Some((best_slot, best_id)) = best {
        if let Some(mut conn) = q.connections.iter_mut().next() {
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::GearActionRequest(GearActionRequestMsg {
                    action_kind: equip_action,
                    param_a: best_slot,
                    param_b: 0,
                    flags: 0,
                }),
            );
        }
        let seq = st
            .gear_ui
            .as_deref_mut()
            .map_or(0, GearUiState::next_sound_seq);
        st.sound_requests.write(PlaySoundRequest {
            relative_path: gear_row_sound_for_item(row, true, &best_id, seq).to_owned(),
        });
    } else if let Some(ref mut inf) = st.inf {
        inf.push_toast(
            "НЕТ ПОДХОДЯЩЕГО СНАРЯЖЕНИЯ В ИНВЕНТАРЕ",
            [0.98, 0.72, 0.28, 1.0],
            ToastKind::Warning,
            ToastIcon::Warning,
        );
    }
}

#[derive(SystemParam)]
struct GearDockDrawQueries<'w, 's> {
    survival_top: Query<'w, 's, &'static ShowsFigure, (With<ContainerScreen>, With<TopScreen>)>,
    creative_top: Query<'w, 's, (), (With<CreativeScreen>, With<TopScreen>)>,
    joined: Query<'w, 's, &'static JoinedGame>,
    player: Query<'w, 's, &'static PlayerHolders, With<Player>>,
    holder_slots: Query<'w, 's, &'static Slots, Without<Player>>,
    custom_data: Query<'w, 's, &'static CustomData>,
}

fn push_border(out: &mut Vec<GuiQuad>, rect: IRect, color: u32) {
    if rect.width() <= 0 || rect.height() <= 0 {
        return;
    }
    out.push(GuiQuad::Fill {
        rect: IRect::from_corners(rect.min, IVec2::new(rect.max.x, rect.min.y + 1)),
        color,
    });
    out.push(GuiQuad::Fill {
        rect: IRect::from_corners(IVec2::new(rect.min.x, rect.max.y - 1), rect.max),
        color,
    });
    out.push(GuiQuad::Fill {
        rect: IRect::from_corners(rect.min, IVec2::new(rect.min.x + 1, rect.max.y)),
        color,
    });
    out.push(GuiQuad::Fill {
        rect: IRect::from_corners(IVec2::new(rect.max.x - 1, rect.min.y), rect.max),
        color,
    });
}

fn flush_quads(layer: &mut GuiLayer, quads: &mut Vec<GuiQuad>) {
    for q in quads.drain(..) {
        layer.push(q);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_gear_dock(
    q: GearDockDrawQueries,
    size: Res<GuiSize>,
    pointer: Res<GuiPointer>,
    font: Option<Res<GuiFont>>,
    creative_content: Option<Res<CreativeTabContent>>,
    world_state: Option<Res<Sector0ClientWorldState>>,
    gear_ui: Option<Res<GearUiState>>,
    icons: ItemIcons,
    mut layer: Single<(&mut GuiLayer, &mut Tooltip), With<GearDockLayer>>,
) {
    let (layer, tooltip) = &mut *layer;
    layer.redraw();
    tooltip.clear();

    let is_creative = if !q.creative_top.is_empty() {
        true
    } else if q.survival_top.iter().any(|fig| fig.0.is_some()) {
        false
    } else {
        return;
    };
    let Some(font) = font else {
        return;
    };

    let layout = compute_gear_dock_layout(*size, is_creative);
    if layout.panel.width() < 48 {
        return;
    }
    let ptr = point(pointer.point());
    let local_id = q
        .joined
        .iter()
        .next()
        .and_then(|j| u32::try_from(j.player_id).ok());
    let local_gear = world_state
        .as_deref()
        .zip(gear_ui.as_deref())
        .and_then(|(ws, gui)| active_local_gear(ws, gui, local_id));

    let cursor_gear_kind = q.player.iter().next().and_then(|holders| {
        let ent = q.holder_slots.get(holders.cursor).ok()?.get(0)?;
        let cd = q.custom_data.get(ent).ok()?;
        let id = cd.0.get_string("sector0_item_id")?;
        lookup_gear_spec(id).map(|sp| sp.kind)
    });

    let mut quads: Vec<GuiQuad> = Vec::with_capacity(96);

    // 1. Panel frame & header (`СНАРЯЖЕНИЕ`).
    quads.push(GuiQuad::Fill {
        rect: layout.panel,
        color: 0xea1a2018,
    });
    push_border(&mut quads, layout.panel, 0xff5e6d4b);
    quads.push(GuiQuad::Fill {
        rect: IRect::from_corners(
            layout.panel.min + IVec2::new(1, 1),
            IVec2::new(layout.panel.max.x - 1, layout.panel.min.y + 12),
        ),
        color: 0xff252e21,
    });
    draw_str_without_shadow(
        &font,
        layout.title_pos.as_vec2(),
        "СНАРЯЖЕНИЕ",
        0xffefe3ba,
        &mut quads,
    );

    // 2. Slot row backgrounds and 18x18 item box frames (drawn BEFORE icons).
    for row in 0..5 {
        let row_rect = layout.slot_rows[row];
        let box_rect = layout.slot_boxes[row];
        let hovered = row_rect.contains(ptr);
        let (equipped_id, dur_q) = slot_equipped_info(local_gear, row);
        let broken = !equipped_id.is_empty() && row < 4 && dur_q == 0;
        let compat_cursor = cursor_gear_kind == Some(SLOT_KINDS[row]);

        let row_bg = if hovered {
            0xe0323d2c
        } else if compat_cursor {
            0xd02b3a24
        } else {
            0xc020261e
        };
        quads.push(GuiQuad::Fill {
            rect: row_rect,
            color: row_bg,
        });
        let box_bg = if broken { 0xff3b1514 } else { 0xff131712 };
        quads.push(GuiQuad::Fill {
            rect: box_rect,
            color: box_bg,
        });
        let box_border = if broken {
            0xffff3b30
        } else if compat_cursor {
            0xff8be86b
        } else if hovered {
            0xffffd477
        } else if !equipped_id.is_empty() {
            0xff7b8c63
        } else {
            0xff404a37
        };
        push_border(&mut quads, box_rect, box_border);
    }
    flush_quads(layer, &mut quads);

    // 3. Native 16x16 ItemIcons inside each equipped gear slot box.
    if let Some(content) = creative_content.as_deref() {
        for row in 0..5 {
            let (equipped_id, _) = slot_equipped_info(local_gear, row);
            if equipped_id.is_empty() {
                continue;
            }
            let stack_opt = content.search_list().iter().find(|stack| {
                stack.patch().iter().any(|entry| {
                    matches!(
                        entry,
                        PatchEntry::Value(Builtin::CustomData(cd))
                            if cd.0.get_string("sector0_item_id") == Some(equipped_id)
                    )
                })
            });
            if let Some(stack) = stack_opt {
                let icon_origin = layout.slot_boxes[row].min + IVec2::ONE;
                icons.draw_stack(layer, icon_origin, stack, Overlays::None);
            }
        }
    }

    // 4. Slot labels, durability bars / RED `"0% РАЗБИТО"` badge, weight, buttons & hover tooltips.
    for row in 0..5 {
        let row_rect = layout.slot_rows[row];
        let box_rect = layout.slot_boxes[row];
        let (equipped_id, dur_q) = slot_equipped_info(local_gear, row);
        let info_x = box_rect.max.x + 3;
        let info_w = (row_rect.max.x - info_x - 2).max(10);
        let top_y = box_rect.min.y + 1;
        let broken = !equipped_id.is_empty() && row < 4 && dur_q == 0;

        if broken {
            draw_str_without_shadow(
                &font,
                Vec2::new(info_x as f32, top_y as f32),
                "0% РАЗБИТО",
                0xffff4a3a,
                &mut quads,
            );
            let bar_rect = IRect::from_corners(
                IVec2::new(info_x, box_rect.min.y + 12),
                IVec2::new(info_x + info_w, box_rect.min.y + 16),
            );
            quads.push(GuiQuad::Fill {
                rect: bar_rect,
                color: 0xff3b1212,
            });
            push_border(&mut quads, bar_rect, 0xffff3b30);
        } else {
            let label_col = if equipped_id.is_empty() {
                0xff9aa38e
            } else {
                0xfffff8df
            };
            draw_str_without_shadow(
                &font,
                Vec2::new(info_x as f32, top_y as f32),
                SLOT_LABELS[row],
                label_col,
                &mut quads,
            );
            if !equipped_id.is_empty() {
                if row < 4 {
                    let frac = (f32::from(dur_q) / 255.0).clamp(0.0, 1.0);
                    let pct = ((u32::from(dur_q) * 100 + 127) / 255).clamp(1, 100);
                    let fill_col = if pct >= 60 {
                        0xff5cd66b
                    } else if pct >= 25 {
                        0xffe8b448
                    } else {
                        0xffe84a3c
                    };
                    let bar_rect = IRect::from_corners(
                        IVec2::new(info_x, box_rect.min.y + 12),
                        IVec2::new(info_x + info_w, box_rect.min.y + 16),
                    );
                    quads.push(GuiQuad::Fill {
                        rect: bar_rect,
                        color: 0xff121611,
                    });
                    let fill_w = ((info_w as f32 * frac).round() as i32).clamp(1, info_w);
                    quads.push(GuiQuad::Fill {
                        rect: IRect::from_corners(
                            bar_rect.min,
                            IVec2::new(bar_rect.min.x + fill_w, bar_rect.max.y),
                        ),
                        color: fill_col,
                    });
                } else {
                    let cap_txt = lookup_gear_spec(equipped_id)
                        .map(|sp| format!("{} ЯЧ.", sp.backpack_slots))
                        .unwrap_or_else(|| "РЮКЗАК".to_owned());
                    draw_str_without_shadow(
                        &font,
                        Vec2::new(info_x as f32, (box_rect.min.y + 10) as f32),
                        &cap_txt,
                        0xffa8d48c,
                        &mut quads,
                    );
                }
            } else {
                draw_str_without_shadow(
                    &font,
                    Vec2::new(info_x as f32, (box_rect.min.y + 10) as f32),
                    "—",
                    0xff626b59,
                    &mut quads,
                );
            }
        }

        if row_rect.contains(ptr) {
            let title = if equipped_id.is_empty() {
                format!("{}: ПУСТО", SLOT_LABELS[row])
            } else {
                gear_display_name_ru(equipped_id)
            };
            let badge = gear_armor_class_badge(equipped_id);
            let compat = cursor_gear_kind == Some(SLOT_KINDS[row]);
            let occupied = !equipped_id.is_empty();
            tooltip.request(ptr, |lines| {
                lines.push(vec![Span::new(title, 0xfffff8df).bold()]);
                if occupied && row < 4 {
                    if dur_q == 0 {
                        lines.push(vec![Span::new("0% РАЗБИТО — НЕТ ЗАЩИТЫ", 0xffff4a3a).bold()]);
                    } else {
                        let pct = ((u32::from(dur_q) * 100 + 127) / 255).clamp(1, 100);
                        let stat = match badge {
                            Some(b) => format!("Класс: {b} · Прочность: {pct}%"),
                            None => format!("Прочность: {pct}%"),
                        };
                        lines.push(vec![Span::new(stat, 0xffb7d49c)]);
                    }
                } else if occupied
                    && let Some(sp) = lookup_gear_spec(equipped_id)
                {
                    lines.push(vec![Span::new(
                        format!("Вместимость: {} слотов", sp.backpack_slots),
                        0xffb7d49c,
                    )]);
                }
                let hint = if compat {
                    "ЛКМ: надеть с курсора"
                } else if occupied {
                    "ЛКМ: снять в инвентарь"
                } else {
                    "ЛКМ: авто-надеть лучший"
                };
                lines.push(vec![Span::new(hint, 0xffd2d6c8)]);
            });
        }
    }

    // Total weight in `кг`.
    let weight_kg = local_gear.map_or(0.0, |g| f32::from(g.total_gear_kg_q) * 0.01);
    let weight_txt = format!("ВЕС: {weight_kg:.1} кг");
    draw_str_without_shadow(
        &font,
        layout.weight_pos.as_vec2(),
        &weight_txt,
        0xffd7cea6,
        &mut quads,
    );

    // Compact buttons: `[ПНВ]` and `[B] РЮКЗАК`.
    let nvg_on = local_gear.is_some_and(|g| (g.gear_flags & GEAR_FLAG_NVG_ACTIVE) != 0);
    let nvg_hov = layout.btn_nvg.contains(ptr);
    let nvg_bg = if nvg_on {
        if nvg_hov { 0xff3b7844 } else { 0xff2b5c33 }
    } else if nvg_hov {
        0xff4d5c3e
    } else {
        0xff272f23
    };
    quads.push(GuiQuad::Fill {
        rect: layout.btn_nvg,
        color: nvg_bg,
    });
    push_border(
        &mut quads,
        layout.btn_nvg,
        if nvg_on { 0xff74f082 } else { 0xff6b7a58 },
    );
    draw_str_without_shadow(
        &font,
        (layout.btn_nvg.min + IVec2::new(4, (layout.btn_nvg.height() - 8) / 2)).as_vec2(),
        "ПНВ",
        if nvg_on { 0xffb8ffbe } else { 0xfffff8df },
        &mut quads,
    );
    if nvg_hov {
        tooltip.request(ptr, |lines| {
            lines.push(vec![Span::new(
                if nvg_on { "ПНВ: ВКЛ (ЛКМ — выкл)" } else { "ПНВ: ВЫКЛ (ЛКМ — вкл)" },
                0xffb8ffbe,
            )]);
        });
    }

    let bp_hov = layout.btn_backpack.contains(ptr);
    let bp_bg = if bp_hov { 0xff5a6b48 } else { 0xff2b3426 };
    quads.push(GuiQuad::Fill {
        rect: layout.btn_backpack,
        color: bp_bg,
    });
    push_border(
        &mut quads,
        layout.btn_backpack,
        if bp_hov { 0xffffd477 } else { 0xff7a8a63 },
    );
    draw_str_without_shadow(
        &font,
        (layout.btn_backpack.min + IVec2::new(3, (layout.btn_backpack.height() - 8) / 2)).as_vec2(),
        "[B] РЮКЗАК",
        0xfffff8df,
        &mut quads,
    );
    if bp_hov {
        tooltip.request(ptr, |lines| {
            lines.push(vec![Span::new("Открыть рюкзак [B] (36 слотов)", 0xffffe599)]);
        });
    }

    flush_quads(layer, &mut quads);
}

#[cfg(test)]
mod tests {
    use super::*;
    use sector0_medical::armor_hook::GEAR_SPECS;

    fn rects_disjoint(a: IRect, b: IRect) -> bool {
        a.max.x <= b.min.x || b.max.x <= a.min.x || a.max.y <= b.min.y || b.max.y <= a.min.y
    }

    #[test]
    fn gear_dock_layout_never_overlaps_inventory_window_or_left_sector0_strip() {
        for (width, height) in [(427, 240), (640, 360), (960, 540)] {
            let size = GuiSize {
                width,
                height,
                scale: 2,
            };
            for is_creative in [false, true] {
                let dock = compute_gear_dock_layout(size, is_creative);
                let (win, win_w, win_h) = if is_creative {
                    (
                        point(CreativeGeometry::window(width, height)),
                        CreativeGeometry::WIDTH,
                        CreativeGeometry::HEIGHT,
                    )
                } else {
                    (
                        point(MenuGeometry::INVENTORY.window(width, height)),
                        MenuGeometry::INVENTORY.width(),
                        MenuGeometry::INVENTORY.height(),
                    )
                };
                let inv_win = IRect::from_corners(win, win + IVec2::new(win_w, win_h));
                assert!(
                    rects_disjoint(dock.panel, inv_win),
                    "{width}x{height} creative={is_creative}: dock {:?} overlapped window {:?}",
                    dock.panel,
                    inv_win
                );
                assert!(dock.panel.min.x >= inv_win.max.x + 4);
                assert!(dock.panel.max.x <= width);
                assert!(dock.panel.width() >= 90);

                // Left `SECTOR-0` strip from creative.rs (`x = (win.x - 59).max(0), w = 56`).
                for row in 0..=3 {
                    let p = IVec2::new((win.x - 59).max(0), win.y + 8 + row * 19);
                    let strip = IRect::from_corners(p, p + IVec2::new(56, 18));
                    assert!(
                        rects_disjoint(dock.panel, strip),
                        "dock {:?} overlapped left SECTOR-0 strip {:?}",
                        dock.panel,
                        strip
                    );
                }

                // All 5 gear rows + buttons stay inside dock panel and pairwise disjoint.
                for i in 0..5 {
                    let r = dock.slot_rows[i];
                    assert!(r.min.x >= dock.panel.min.x && r.max.x <= dock.panel.max.x);
                    assert!(r.min.y >= dock.panel.min.y && r.max.y <= dock.panel.max.y);
                    for j in (i + 1)..5 {
                        assert!(rects_disjoint(r, dock.slot_rows[j]));
                    }
                    assert!(rects_disjoint(r, dock.btn_nvg));
                    assert!(rects_disjoint(r, dock.btn_backpack));
                }
                assert!(rects_disjoint(dock.btn_nvg, dock.btn_backpack));
                assert!(dock.btn_nvg.max.y <= dock.panel.max.y);
                assert!(dock.btn_backpack.max.y <= dock.panel.max.y);
            }
        }
    }

    #[test]
    fn creative_gear_indices_cover_all_gear_specs_and_plate_quick_swap_picks_damaged_side() {
        for (idx, spec) in GEAR_SPECS.iter().enumerate() {
            assert_eq!(creative_gear_index_from_id(spec.id), Some(idx as u8));
        }
        assert_eq!(creative_gear_index_from_id("ak12_2023"), None);

        let mut g = PlayerGearSyncMsg {
            entity_id: 1,
            helmet_id: String::new(),
            helmet_dur_q: 0,
            vest_id: GEAR_ID_VEST_6B45.to_owned(),
            vest_dur_q: 255,
            front_plate_id: String::new(),
            front_plate_dur_q: 0,
            back_plate_id: String::new(),
            back_plate_dur_q: 0,
            backpack_id: String::new(),
            gear_flags: 0,
            active_action_kind: 255,
            active_action_progress_q: 0,
            total_gear_kg_q: 0,
        };
        assert_eq!(pick_quick_swap_plate_action(&g), GEAR_ACTION_SWAP_FRONT_PLATE);
        g.front_plate_id = GEAR_ID_PLATE_CERAMIC_4.to_owned();
        g.front_plate_dur_q = 200;
        assert_eq!(pick_quick_swap_plate_action(&g), GEAR_ACTION_SWAP_BACK_PLATE);
        g.back_plate_id = GEAR_ID_PLATE_CERAMIC_4.to_owned();
        g.back_plate_dur_q = 120;
        assert_eq!(pick_quick_swap_plate_action(&g), GEAR_ACTION_SWAP_BACK_PLATE);
        g.front_plate_dur_q = 0;
        assert_eq!(pick_quick_swap_plate_action(&g), GEAR_ACTION_SWAP_FRONT_PLATE);
    }
}
