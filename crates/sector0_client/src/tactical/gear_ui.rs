use bevy::prelude::*;
use mcrs_minecraft_client_world::joined_game::JoinedGame;
use mcrs_minecraft_client_world::player::Player;
use mcrs_minecraft_client_world::screen::Screen;
use mcrs_minecraft_engine_item::Selected;
use mcrs_minecraft_gui_screen::ScreenStack;
use mcrs_minecraft_network::client::ClientConnection;
use sector0_protocol::ClientMessage;
use sector0_protocol::messages::{
    BackpackContentsSyncMsg, BackpackSlotEntry, GEAR_ACTION_BACKPACK_MOVE,
    GEAR_ACTION_CLOSE_BACKPACK, GEAR_ACTION_OPEN_BACKPACK, GEAR_ACTION_REMOVE_BACK_PLATE,
    GEAR_ACTION_REMOVE_FRONT_PLATE, GEAR_ACTION_TOGGLE_NVG, GEAR_ACTION_UNEQUIP_BACKPACK,
    GEAR_ACTION_UNEQUIP_HELMET, GEAR_ACTION_UNEQUIP_VEST, GEAR_FLAG_NVG_ACTIVE,
    GearActionRequestMsg, MagPackActionMsg, MagPackSessionSyncMsg, PlayerGearSyncMsg,
    WeaponActionRequestMsg, WeaponAttachSwapRequestMsg,
};

use crate::audio::PlaySoundRequest;
use crate::infantry::control::active_weapon_state;
use crate::infantry::state::InfantryControlState;
use crate::protocol_bridge::{Sector0ClientWorldState, send_sector0_client_message};
use crate::tactical::artillery::ArtilleryMapState;
use crate::tactical::radio_ew::RadioEwState;
use crate::tactical::uav::UavControlState;
use crate::vehicle::control::VehicleControlState;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GearPanelKind {
    #[default]
    None,
    PlateCarrier,
    Backpack,
    WeaponCustomize,
    MagPacking,
}

#[derive(Clone, Debug, Default)]
pub struct QaGearPreview {
    pub gear: Option<PlayerGearSyncMsg>,
    pub backpack: Option<BackpackContentsSyncMsg>,
    pub mag_pack: Option<MagPackSessionSyncMsg>,
}

#[derive(Resource, Debug, Default)]
pub struct GearUiState {
    pub active_panel: GearPanelKind,
    pub selected_row: usize,
    pub selected_bp_slot: usize,
    pub customize_slot: u8,
    pub qa: QaGearPreview,
}

impl GearUiState {
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.active_panel != GearPanelKind::None
    }
}

#[must_use]
pub fn active_local_gear<'a>(
    world: &'a Sector0ClientWorldState,
    gear_ui: &'a GearUiState,
    local_entity_id: Option<u32>,
) -> Option<&'a PlayerGearSyncMsg> {
    gear_ui
        .qa
        .gear
        .as_ref()
        .or_else(|| local_entity_id.and_then(|eid| world.player_gear.get(&eid)))
}

#[must_use]
pub fn active_backpack<'a>(
    world: &'a Sector0ClientWorldState,
    gear_ui: &'a GearUiState,
) -> Option<&'a BackpackContentsSyncMsg> {
    gear_ui.qa.backpack.as_ref().or(world.backpack.as_ref())
}

#[must_use]
pub fn active_mag_pack<'a>(
    world: &'a Sector0ClientWorldState,
    gear_ui: &'a GearUiState,
) -> Option<&'a MagPackSessionSyncMsg> {
    gear_ui.qa.mag_pack.as_ref().or(world.mag_pack.as_ref())
}

#[must_use]
pub fn sample_qa_gear_preview() -> QaGearPreview {
    QaGearPreview {
        gear: Some(PlayerGearSyncMsg {
            entity_id: 1,
            helmet_id: "helmet_opscore_fast".to_owned(),
            helmet_dur_q: 235,
            vest_id: "vest_jpc_avs".to_owned(),
            vest_dur_q: 210,
            front_plate_id: "plate_ceramic_4".to_owned(),
            front_plate_dur_q: 168,
            back_plate_id: "plate_uhmwpe_3".to_owned(),
            back_plate_dur_q: 245,
            backpack_id: "backpack_raid_large".to_owned(),
            gear_flags: GEAR_FLAG_NVG_ACTIVE,
            active_action_kind: 255,
            active_action_progress_q: 0,
            total_gear_kg_q: 1840, // 18.40 kg
        }),
        backpack: Some(BackpackContentsSyncMsg {
            backpack_id: "backpack_raid_large".to_owned(),
            capacity: 24,
            open: true,
            total_weight_kg_q: 840,
            slots: vec![
                BackpackSlotEntry {
                    slot_index: 0,
                    item_id: "mag_ak12_30".to_owned(),
                    display_name: "AK12 MAG 30".to_owned(),
                    count: 1,
                    durability_q: 255,
                },
                BackpackSlotEntry {
                    slot_index: 1,
                    item_id: "ammo_box_545".to_owned(),
                    display_name: "5.45 BP X60".to_owned(),
                    count: 60,
                    durability_q: 255,
                },
                BackpackSlotEntry {
                    slot_index: 2,
                    item_id: "med_ifak".to_owned(),
                    display_name: "IFAK MEDKIT".to_owned(),
                    count: 1,
                    durability_q: 220,
                },
                BackpackSlotEntry {
                    slot_index: 3,
                    item_id: "grenade_m67".to_owned(),
                    display_name: "M67 FRAG".to_owned(),
                    count: 2,
                    durability_q: 255,
                },
            ],
        }),
        mag_pack: Some(MagPackSessionSyncMsg {
            active: true,
            mag_slot: 1,
            box_slot: 2,
            mag_id: "mag_ak12_30".to_owned(),
            mag_cap: 30,
            mag_rounds: vec![1; 19],
            box_ammo_id: 1,
            box_count: 41,
            box_cap: 60,
            reject_reason: 0,
        }),
    }
}

fn send_panel_close_packet(panel: GearPanelKind, conn: &mut ClientConnection) {
    match panel {
        GearPanelKind::Backpack => {
            let _ = send_sector0_client_message(
                conn,
                &ClientMessage::GearActionRequest(GearActionRequestMsg {
                    action_kind: GEAR_ACTION_CLOSE_BACKPACK,
                    param_a: 0,
                    param_b: 0,
                    flags: 0,
                }),
            );
        }
        GearPanelKind::WeaponCustomize => {
            let _ = send_sector0_client_message(
                conn,
                &ClientMessage::WeaponActionRequest(WeaponActionRequestMsg {
                    action: 6,
                    preferred_mag_slot: -1,
                }),
            );
        }
        GearPanelKind::MagPacking => {
            let _ = send_sector0_client_message(
                conn,
                &ClientMessage::MagPackAction(MagPackActionMsg {
                    op: 1,
                    mag_slot: 0,
                    box_slot: 255,
                }),
            );
        }
        GearPanelKind::None | GearPanelKind::PlateCarrier => {}
    }
}

#[allow(clippy::too_many_arguments)]
pub fn poll_gear_ui_controls(
    keys: Res<ButtonInput<KeyCode>>,
    screens: Option<Res<ScreenStack>>,
    screen_state: Option<Res<Screen>>,
    world_state: Res<Sector0ClientWorldState>,
    vehicle_ctrl: Res<VehicleControlState>,
    inf: Res<InfantryControlState>,
    uav: Res<UavControlState>,
    arty: Res<ArtilleryMapState>,
    radio: Res<RadioEwState>,
    joined: Query<&JoinedGame>,
    selected_q: Query<&Selected, With<Player>>,
    mut connections: Query<&mut ClientConnection>,
    mut gear_ui: ResMut<GearUiState>,
    mut sound_requests: MessageWriter<PlaySoundRequest>,
) {
    // Auto-switch to MagPacking if server activates a session.
    if world_state.mag_pack.as_ref().is_some_and(|m| m.active)
        && gear_ui.active_panel == GearPanelKind::None
    {
        gear_ui.active_panel = GearPanelKind::MagPacking;
    }

    let screen_open = screens.as_ref().is_some_and(|s| !s.is_empty())
        || screen_state.as_deref().is_some_and(|s| *s != Screen::None);
    if screen_open
        || vehicle_ctrl.is_seated()
        || uav.is_live_feed()
        || uav.tablet_open
        || arty.open
        || radio.radio_panel_open
        || radio.ew_panel_open
    {
        return;
    }

    let _local_id = joined
        .iter()
        .next()
        .and_then(|j| u32::try_from(j.player_id).ok());

    let held_slot = selected_q.iter().next().map(|s| s.0.min(8)).unwrap_or(0);

    // `G` — Plate Carrier / Tactical Gear panel (on foot).
    if keys.just_pressed(KeyCode::KeyG) {
        let prev = gear_ui.active_panel;
        if prev == GearPanelKind::PlateCarrier {
            gear_ui.active_panel = GearPanelKind::None;
        } else {
            if let Some(mut conn) = connections.iter_mut().next() {
                send_panel_close_packet(prev, &mut conn);
            }
            gear_ui.active_panel = GearPanelKind::PlateCarrier;
            gear_ui.selected_row = 0;
        }
        sound_requests.write(PlaySoundRequest {
            relative_path: "gear/vest_velcro_1.ogg".to_owned(),
        });
        return;
    }

    // `B` — Backpack panel (on foot).
    if keys.just_pressed(KeyCode::KeyB) {
        let prev = gear_ui.active_panel;
        let opening = prev != GearPanelKind::Backpack;
        if let Some(mut conn) = connections.iter_mut().next() {
            if opening {
                send_panel_close_packet(prev, &mut conn);
            }
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::GearActionRequest(GearActionRequestMsg {
                    action_kind: if opening {
                        GEAR_ACTION_OPEN_BACKPACK
                    } else {
                        GEAR_ACTION_CLOSE_BACKPACK
                    },
                    param_a: 0,
                    param_b: 0,
                    flags: 0,
                }),
            );
        }
        gear_ui.active_panel = if opening {
            GearPanelKind::Backpack
        } else {
            GearPanelKind::None
        };
        sound_requests.write(PlaySoundRequest {
            relative_path: if opening {
                "gear/backpack_zip_open_1.ogg".to_owned()
            } else {
                "gear/backpack_zip_close_1.ogg".to_owned()
            },
        });
        return;
    }

    // `C` — Diegetic Weapon Customize Callout when holding a firearm.
    if keys.just_pressed(KeyCode::KeyC) && active_weapon_state(&world_state, &inf).is_some() {
        let prev = gear_ui.active_panel;
        let opening = prev != GearPanelKind::WeaponCustomize;
        if let Some(mut conn) = connections.iter_mut().next() {
            if opening {
                send_panel_close_packet(prev, &mut conn);
            }
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::WeaponActionRequest(WeaponActionRequestMsg {
                    action: 6,
                    preferred_mag_slot: -1,
                }),
            );
        }
        gear_ui.active_panel = if opening {
            GearPanelKind::WeaponCustomize
        } else {
            GearPanelKind::None
        };
        sound_requests.write(PlaySoundRequest {
            relative_path: "weapon/attach_click.ogg".to_owned(),
        });
        return;
    }

    if !gear_ui.is_open() {
        return;
    }

    if keys.just_pressed(KeyCode::Escape) {
        let prev = gear_ui.active_panel;
        if let Some(mut conn) = connections.iter_mut().next() {
            send_panel_close_packet(prev, &mut conn);
        }
        gear_ui.active_panel = GearPanelKind::None;
        return;
    }

    let Some(mut conn) = connections.iter_mut().next() else {
        return;
    };

    match gear_ui.active_panel {
        GearPanelKind::PlateCarrier => {
            if keys.just_pressed(KeyCode::ArrowDown) {
                gear_ui.selected_row = (gear_ui.selected_row + 1) % 6;
            } else if keys.just_pressed(KeyCode::ArrowUp) {
                gear_ui.selected_row = (gear_ui.selected_row + 5) % 6;
            } else if keys.just_pressed(KeyCode::Enter) || keys.just_pressed(KeyCode::Space) {
                let action_kind = match gear_ui.selected_row {
                    0 => GEAR_ACTION_UNEQUIP_HELMET,
                    1 => GEAR_ACTION_UNEQUIP_VEST,
                    2 => GEAR_ACTION_REMOVE_FRONT_PLATE,
                    3 => GEAR_ACTION_REMOVE_BACK_PLATE,
                    4 => GEAR_ACTION_UNEQUIP_BACKPACK,
                    _ => GEAR_ACTION_TOGGLE_NVG,
                };
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::GearActionRequest(GearActionRequestMsg {
                        action_kind,
                        param_a: 0,
                        param_b: 0,
                        flags: 0,
                    }),
                );
                sound_requests.write(PlaySoundRequest {
                    relative_path: "gear/plate_slide_ceramic_1.ogg".to_owned(),
                });
            }
        }
        GearPanelKind::Backpack => {
            let cap = active_backpack(&world_state, &gear_ui)
                .map(|b| usize::from(b.capacity.max(1)))
                .unwrap_or(18);
            if keys.just_pressed(KeyCode::ArrowRight) {
                gear_ui.selected_bp_slot = (gear_ui.selected_bp_slot + 1) % cap;
            } else if keys.just_pressed(KeyCode::ArrowLeft) {
                gear_ui.selected_bp_slot = (gear_ui.selected_bp_slot + cap - 1) % cap;
            } else if keys.just_pressed(KeyCode::Enter) {
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::GearActionRequest(GearActionRequestMsg {
                        action_kind: GEAR_ACTION_BACKPACK_MOVE,
                        param_a: held_slot,
                        param_b: gear_ui.selected_bp_slot.min(29) as u8,
                        flags: 1, // bp -> inv
                    }),
                );
            }
        }
        GearPanelKind::WeaponCustomize => {
            if keys.just_pressed(KeyCode::ArrowDown) || keys.just_pressed(KeyCode::KeyF) {
                gear_ui.customize_slot = (gear_ui.customize_slot + 1) % 5;
            } else if keys.just_pressed(KeyCode::ArrowUp) {
                gear_ui.customize_slot = (gear_ui.customize_slot + 4) % 5;
            } else if keys.just_pressed(KeyCode::Backspace) {
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::WeaponAttachSwapRequest(WeaponAttachSwapRequestMsg {
                        weapon_slot: held_slot,
                        slot_kind: gear_ui.customize_slot,
                        target_inv_slot: -1,
                    }),
                );
                sound_requests.write(PlaySoundRequest {
                    relative_path: "weapon/attach_detach.ogg".to_owned(),
                });
            }
        }
        GearPanelKind::MagPacking => {
            if let Some(mp) = active_mag_pack(&world_state, &gear_ui) {
                if keys.just_pressed(KeyCode::Space) || keys.just_pressed(KeyCode::Enter) {
                    let _ = send_sector0_client_message(
                        &mut conn,
                        &ClientMessage::MagPackAction(MagPackActionMsg {
                            op: 3, // LoadOne
                            mag_slot: mp.mag_slot,
                            box_slot: mp.box_slot,
                        }),
                    );
                    sound_requests.write(PlaySoundRequest {
                        relative_path: "weapon/mag_load_click.ogg".to_owned(),
                    });
                } else if keys.just_pressed(KeyCode::Backspace) {
                    let _ = send_sector0_client_message(
                        &mut conn,
                        &ClientMessage::MagPackAction(MagPackActionMsg {
                            op: 4, // UnloadOne
                            mag_slot: mp.mag_slot,
                            box_slot: mp.box_slot,
                        }),
                    );
                }
            }
        }
        GearPanelKind::None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_gear_preview_populates_plate_carrier_backpack_and_mag_pack() {
        let p = sample_qa_gear_preview();
        let g = p.gear.expect("gear");
        assert!((f32::from(g.total_gear_kg_q) * 0.01 - 18.4).abs() < 0.01);
        assert_eq!(p.backpack.expect("bp").slots.len(), 4);
        assert_eq!(p.mag_pack.expect("mp").mag_rounds.len(), 19);
    }
}
