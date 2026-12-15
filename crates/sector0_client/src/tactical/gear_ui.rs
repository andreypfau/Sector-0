use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use mcrs_minecraft_client_world::joined_game::JoinedGame;
use mcrs_minecraft_client_world::player::Player;
use mcrs_minecraft_client_world::screen::Screen;
use mcrs_minecraft_engine_item::Selected;
use mcrs_minecraft_gui_screen::ScreenStack;
use mcrs_minecraft_network::client::ClientConnection;
use sector0_protocol::ClientMessage;
use sector0_protocol::messages::{
    BackpackContentsSyncMsg, BackpackSlotEntry, GEAR_ACTION_BACKPACK_MOVE,
    GEAR_ACTION_CLOSE_BACKPACK, GEAR_ACTION_EQUIP_BACKPACK, GEAR_ACTION_EQUIP_HELMET,
    GEAR_ACTION_EQUIP_VEST, GEAR_ACTION_OPEN_BACKPACK, GEAR_ACTION_REMOVE_BACK_PLATE,
    GEAR_ACTION_REMOVE_FRONT_PLATE, GEAR_ACTION_SWAP_BACK_PLATE, GEAR_ACTION_SWAP_FRONT_PLATE,
    GEAR_ACTION_TOGGLE_NVG, GEAR_ACTION_UNEQUIP_BACKPACK, GEAR_ACTION_UNEQUIP_HELMET,
    GEAR_ACTION_UNEQUIP_VEST, GEAR_FLAG_NVG_ACTIVE, GearActionRequestMsg, MagPackActionMsg,
    MagPackSessionSyncMsg, PlayerGearSyncMsg, WeaponActionRequestMsg, WeaponAttachSwapRequestMsg,
};

use super::bench::tray::{Load, Stock, Tray};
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
    pub(crate) bench: Option<super::bench::Bench>,
    prepared: Load,
    prepared_id: Option<&'static str>,
    subscribe_after: f32,
    pending: Option<Receipt>,
    pub active_panel: GearPanelKind,
    pub selected_row: usize,
    pub selected_bp_slot: usize,
    pub customize_slot: u8,
    /// Candidate inventory slot (`0..=35`) for mounting/swapping weapon attachments in `WeaponCustomize`.
    pub customize_candidate_slot: u8,
    /// Display name of the currently selected compatible inventory attachment (or empty if none).
    pub customize_candidate_name: String,
    /// Number of compatible inventory candidates for the currently selected slot.
    pub customize_candidate_count: usize,
    /// Client-side cursor for `MagPackAction(SwitchBoxSlot)` so `Tab` advances through all 36 slots cleanly.
    pub mag_pack_candidate_box_slot: u8,
    last_server_mag_pack_active: bool,
    pub qa: QaGearPreview,
}

#[derive(SystemParam)]
pub struct GearUiGuard<'w> {
    assets: Option<Res<'w, crate::render::geo_gbuffer::Sector0AssetsRoot>>,
    screens: Option<Res<'w, ScreenStack>>,
    screen_state: Option<Res<'w, Screen>>,
    vehicle_ctrl: Res<'w, VehicleControlState>,
    inf: ResMut<'w, InfantryControlState>,
    catalog: Option<Res<'w, crate::infantry::catalog::ClientWeaponCatalog>>,
    uav: Res<'w, UavControlState>,
    arty: Res<'w, ArtilleryMapState>,
    radio: Res<'w, RadioEwState>,
}

#[derive(SystemParam)]
pub struct BenchInventory<'w, 's> {
    player: Query<
        'w,
        's,
        (
            &'static mcrs_minecraft_engine_item::Slots,
            Option<&'static mcrs_minecraft_game_mode::Abilities>,
        ),
        With<Player>,
    >,
    items: Query<
        'w,
        's,
        (
            &'static mcrs_minecraft_item_component::CustomData,
            Option<&'static mcrs_minecraft_item_component::Count>,
        ),
    >,
}
impl BenchInventory<'_, '_> {
    pub(crate) fn compatible_attachments(
        &self,
        catalog: &crate::infantry::catalog::ClientWeaponCatalog,
        weapon_id: &str,
        slot_kind: u8,
    ) -> Vec<(u8, String)> {
        let Some(slot) = sector0_weapons::AttachSlotKind::from_wire_tag(slot_kind) else {
            return Vec::new();
        };
        let Some(weapon) = catalog.weapon_def(weapon_id) else {
            return Vec::new();
        };
        let iface = weapon.slot_interfaces.for_slot(slot);
        let Ok((slots, _)) = self.player.single() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for idx in 0..36usize {
            let Some(ent) = slots.get(idx) else {
                continue;
            };
            let Ok((cd, _)) = self.items.get(ent) else {
                continue;
            };
            let Some(item_id) = cd.0.get_string("sector0_item_id") else {
                continue;
            };
            if let Some(att) = catalog.attachment_def(item_id)
                && att.slot == slot
                && att.mount_interface == iface
            {
                let label = if att.display_name.is_empty() {
                    att.id.clone()
                } else {
                    att.display_name.clone()
                };
                out.push((idx as u8, label));
            }
        }
        out
    }

    fn stock(&self, catalog: &super::bench::tray::Catalog) -> Stock {
        let mut stock = Stock::default();
        let Some((slots, abilities)) = self.player.iter().next() else {
            return stock;
        };
        stock.creative = abilities.is_some_and(|a| a.instant_build);
        for slot in 0..36 {
            let Some(entity) = slots.get(slot) else {
                stock.space = true;
                continue;
            };
            if let Ok((cd, qty)) = self.items.get(entity)
                && let Some(id) = cd.0.get_string("sector0_item_id")
                && let Some(i) = catalog.items.iter().position(|v| v.id == id)
                && let Some(count) = stock.counts.get_mut(i)
            {
                *count += u16::from(qty.map_or(1, |n| n.get()));
            }
        }
        stock
    }
}
#[derive(Clone, Copy, Debug)]
struct Receipt {
    catalog: &'static super::bench::tray::Catalog,
    next: Load,
    before: Stock,
    until: f32,
}
impl Receipt {
    fn accepted(self, old: Load, now: Stock) -> bool {
        if self.before.creative {
            return true;
        }
        let delta = |i: usize, up: bool| {
            self.before
                .counts
                .get(i)
                .zip(now.counts.get(i))
                .is_some_and(|(a, b)| if up { b > a } else { b < a })
        };
        (old.battery == self.next.battery || delta(0, old.battery))
            && (old.item == self.next.item
                || (old.item.is_none_or(|i| delta(i, true))
                    && self.next.item.is_none_or(|i| delta(i, false))))
    }
}

impl GearUiState {
    fn for_model(&self, id: &str) -> Load {
        if self.prepared_id == Some(id) {
            self.prepared
        } else {
            Load::default()
        }
    }

    #[must_use]
    pub fn is_open(&self) -> bool {
        self.bench.is_some() || self.active_panel != GearPanelKind::None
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

fn reconcile_gear_panel_state(
    gear_ui: &mut GearUiState,
    world_state: &Sector0ClientWorldState,
    has_active_weapon: bool,
) {
    let server_mag_pack_active = world_state.mag_pack.as_ref().is_some_and(|m| m.active);
    if server_mag_pack_active
        && !gear_ui.last_server_mag_pack_active
        && gear_ui.active_panel == GearPanelKind::None
    {
        gear_ui.active_panel = GearPanelKind::MagPacking;
    }
    gear_ui.last_server_mag_pack_active = server_mag_pack_active;

    // Never keep an invisible modal open if its backing state is absent or ended.
    if gear_ui.active_panel == GearPanelKind::MagPacking
        && active_mag_pack(world_state, gear_ui).is_none_or(|m| !m.active)
    {
        gear_ui.active_panel = GearPanelKind::None;
    }
    if gear_ui.active_panel == GearPanelKind::WeaponCustomize
        && gear_ui.qa.gear.is_none()
        && !has_active_weapon
    {
        gear_ui.active_panel = GearPanelKind::None;
    }
}

#[allow(clippy::too_many_arguments)]
pub fn poll_gear_ui_controls(
    bag: BenchInventory,
    time: Res<Time>,
    mut wheel: MessageReader<bevy::input::mouse::MouseWheel>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    window_q: Query<&Window, With<PrimaryWindow>>,
    mut guard: GearUiGuard,
    world_state: Res<Sector0ClientWorldState>,
    joined: Query<&JoinedGame>,
    selected_q: Query<&Selected, With<Player>>,
    mut connections: Query<&mut ClientConnection>,
    mut gear_ui: ResMut<GearUiState>,
    mut sound_requests: MessageWriter<PlaySoundRequest>,
    mut cues: MessageWriter<crate::audio::InterfaceCue>,
) {
    if joined.is_empty() {
        gear_ui.pending = None;
        gear_ui.prepared = Load::default();
        gear_ui.prepared_id = None;
        gear_ui.subscribe_after = 0.;
        gear_ui.bench = None;
        gear_ui.active_panel = GearPanelKind::None;
        gear_ui.last_server_mag_pack_active = false;
        guard.inf.customize_open = false;
        return;
    }
    let snapshot = world_state.bench_snapshot.as_ref();
    if snapshot.is_none()
        && time.elapsed_secs() >= gear_ui.subscribe_after
        && let Some(mut conn) = connections.iter_mut().next()
    {
        gear_ui.subscribe_after = time.elapsed_secs() + 2.;
        let _ = send_sector0_client_message(
            &mut conn,
            &ClientMessage::UavEquipmentAction(sector0_protocol::messages::UavEquipmentActionMsg {
                action: sector0_protocol::messages::BENCH_SUBSCRIBE,
                target_uav_id: 0,
                eye_pos: [0.; 3],
                look_dir: [0., 0., -1.],
                drone_id: String::new(),
                battery_installed: false,
                payload_id: String::new(),
                fiber_spool: false,
            }),
        );
    }
    if let Some(s) = snapshot {
        gear_ui.prepared_id = ["mavic_3t", "fpv_quad_10", "rq20_puma"]
            .into_iter()
            .find(|id| *id == s.drone_id);
        gear_ui.prepared = Load {
            battery: s.battery_installed,
            item: None,
        };
        if let Some(t) = gear_ui.bench.and_then(|b| b.tray)
            && s.drone_id == t.catalog.id
        {
            gear_ui.prepared.item = t.catalog.items.iter().position(|c| c.id == s.item_id);
        }
    }
    if let Some(req) = gear_ui.pending {
        let now = bag.stock(req.catalog);
        let confirmed = snapshot.map_or_else(
            || req.accepted(gear_ui.for_model(req.catalog.id), now),
            |s| {
                s.drone_id == req.catalog.id
                    && s.battery_installed == req.next.battery
                    && s.item_id
                        == req
                            .next
                            .item
                            .and_then(|i| req.catalog.items.get(i))
                            .map_or("", |c| c.id.as_str())
            },
        );
        if confirmed {
            gear_ui.prepared = req.next;
            gear_ui.prepared_id = Some(req.catalog.id);
            gear_ui.pending = None;
            if let Some(t) = gear_ui.bench.as_mut().and_then(|b| b.tray.as_mut())
                && t.catalog.id == req.catalog.id
            {
                t.confirmed(req.next);
            }
            cues.write(crate::audio::InterfaceCue {
                clip: "uav/drop_servo_click.ogg",
                gain: 0.22,
                rate: 1.05,
            });
        } else if time.elapsed_secs() > req.until {
            gear_ui.pending = None;
        }
    }
    let has_active_weapon = active_weapon_state(&world_state, &guard.inf).is_some();
    reconcile_gear_panel_state(&mut gear_ui, &world_state, has_active_weapon);

    let screen_open = guard.screens.as_ref().is_some_and(|s| !s.is_empty())
        || guard
            .screen_state
            .as_deref()
            .is_some_and(|s| *s != Screen::None);
    if screen_open
        || guard.vehicle_ctrl.is_seated()
        || guard.uav.is_live_feed()
        || guard.uav.tablet_open
        || guard.uav.launcher_panel_open
        || guard.arty.open
        || guard.radio.radio_panel_open
        || guard.radio.ew_panel_open
        || guard.inf.med_inspect_open
    {
        gear_ui.bench = None;
        guard.inf.customize_open = false;
        return;
    }
    guard.inf.customize_open = gear_ui.active_panel == GearPanelKind::WeaponCustomize;

    let turns = wheel
        .read()
        .map(|ev| match ev.unit {
            bevy::input::mouse::MouseScrollUnit::Pixel => ev.y / 60.,
            bevy::input::mouse::MouseScrollUnit::Line => ev.y,
        })
        .sum::<f32>();
    let model = guard
        .uav
        .held_model
        .or_else(|| guard.uav.held_display.filter(|d| d.is_benchable()).map(|d| d.id()));
    if let Some(mut view) = gear_ui.bench {
        let close =
            keys.clear_just_pressed(KeyCode::Escape) || keys.clear_just_pressed(KeyCode::KeyC);
        if let Some(t) = view.tray.as_mut() {
            t.load = gear_ui.for_model(t.catalog.id);
            t.stock = bag.stock(t.catalog);
            t.busy = gear_ui.pending.is_some();
            if close || model != Some(view.id) {
                t.close();
            } else if keys.clear_just_pressed(KeyCode::KeyF) {
                t.flip();
            }
        } else if close {
            gear_ui.bench = None;
            return;
        }
        if window_q
            .iter()
            .next()
            .is_none_or(|w| !view.update(w, &buttons, turns, time.delta_secs()))
        {
            gear_ui.bench = None;
            return;
        }
        if let Some(t) = view.tray.as_mut()
            && let Some(next) = t.change.take()
            && gear_ui.pending.is_none()
            && let Some(mut conn) = connections.iter_mut().next()
        {
            let msg = sector0_protocol::messages::UavEquipmentActionMsg {
                action: 5,
                target_uav_id: 0,
                eye_pos: [0.; 3],
                look_dir: [0., 0., -1.],
                drone_id: view.id.to_owned(),
                battery_installed: next.battery,
                payload_id: next
                    .item
                    .and_then(|i| t.catalog.items.get(i))
                    .map(|c| c.id.clone())
                    .unwrap_or_default(),
                fiber_spool: false,
            };
            if send_sector0_client_message(&mut conn, &ClientMessage::UavEquipmentAction(msg))
                .is_ok()
            {
                gear_ui.pending = Some(Receipt {
                    catalog: t.catalog,
                    next,
                    before: t.stock,
                    until: time.elapsed_secs() + 2.5,
                });
                t.busy = true;
            }
        }
        gear_ui.bench = Some(view);
        return;
    }
    let shift_down = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    // Plain RMB places/launches the held drone (handled in uav.rs);
    // Bench opens on `C`, `Shift+E`, or `Shift+RMB` matching Java Sector0Keybinds.
    if !gear_ui.is_open()
        && let Some(id) = model
        && (keys.clear_just_pressed(KeyCode::KeyC)
            || (matches!(id, "mavic_3t" | "fpv_quad_10" | "rq20_puma")
                && shift_down
                && (keys.clear_just_pressed(KeyCode::KeyE)
                    || buttons.just_pressed(MouseButton::Right))))
    {
        let mut view = super::bench::Bench::new(id);
        if let Some(mut t) = guard.assets.as_ref().and_then(|a| Tray::open_for(&a.0, id)) {
            t.load = gear_ui.for_model(id);
            if let Some(s) = snapshot
                && s.drone_id == id
            {
                t.load.item = t.catalog.items.iter().position(|c| c.id == s.item_id);
            }
            t.stock = bag.stock(t.catalog);
            view.tray = Some(t);
        }
        gear_ui.bench = Some(view);
        return;
    }

    let _local_id = joined
        .iter()
        .next()
        .and_then(|j| u32::try_from(j.player_id).ok());

    let held_slot = selected_q.iter().next().map(|s| s.0.min(8)).unwrap_or(0);
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);

    // `Shift+R` — Close active Magazine Packing, or request opening one when not holding a firearm.
    // Panel only opens once the server confirms an active session so non-magazine slots never trap input.
    if shift && keys.just_pressed(KeyCode::KeyR) {
        let prev = gear_ui.active_panel;
        if prev == GearPanelKind::MagPacking {
            if let Some(mut conn) = connections.iter_mut().next() {
                send_panel_close_packet(GearPanelKind::MagPacking, &mut conn);
            }
            gear_ui.active_panel = GearPanelKind::None;
            sound_requests.write(PlaySoundRequest {
                relative_path: "weapon/ammo_box_open.ogg".to_owned(),
            });
            return;
        }
        if !has_active_weapon {
            if let Some(mut conn) = connections.iter_mut().next() {
                send_panel_close_packet(prev, &mut conn);
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::MagPackAction(MagPackActionMsg {
                        op: 0, // Open
                        mag_slot: held_slot,
                        box_slot: 255,
                    }),
                );
            }
            if prev != GearPanelKind::None {
                gear_ui.active_panel = GearPanelKind::None;
            }
            return;
        }
    }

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

    // `C` — Live 3D Weapon Customization when holding a firearm (consume key so mcrs cave toggle doesn't fire).
    if active_weapon_state(&world_state, &guard.inf).is_some()
        && keys.clear_just_pressed(KeyCode::KeyC)
    {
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
        guard.inf.customize_open = opening;
        sound_requests.write(PlaySoundRequest {
            relative_path: "weapon/attach_click.ogg".to_owned(),
        });
        return;
    }

    if !gear_ui.is_open() {
        return;
    }

    if keys.just_pressed(KeyCode::Escape) {
        keys.clear_just_pressed(KeyCode::Escape);
        let prev = gear_ui.active_panel;
        if let Some(mut conn) = connections.iter_mut().next() {
            send_panel_close_packet(prev, &mut conn);
        }
        gear_ui.active_panel = GearPanelKind::None;
        guard.inf.customize_open = false;
        return;
    }

    let Some(mut conn) = connections.iter_mut().next() else {
        return;
    };

    let (win_w, win_h, cursor_px) = window_q
        .iter()
        .next()
        .map(|w| {
            (
                w.physical_width() as f32,
                w.physical_height() as f32,
                w.physical_cursor_position(),
            )
        })
        .unwrap_or((1280.0, 720.0, None));
    let lmb_just = buttons.just_pressed(MouseButton::Left);
    let rmb_just = buttons.just_pressed(MouseButton::Right);

    match gear_ui.active_panel {
        GearPanelKind::PlateCarrier => {
            // Mouse row hover/click hitboxes matching `draw_plate_carrier_panel`.
            let pw = 290.0_f32;
            let ph = 312.0_f32;
            let ox = win_w - pw - 20.0;
            let oy = (win_h - ph) * 0.5;
            let mut mouse_equip = false;
            let mut mouse_unequip = false;
            if let Some(cp) = cursor_px
                && cp.x >= ox + 10.0
                && cp.x <= ox + pw - 10.0
            {
                for idx in 0..6 {
                    let ry = oy + 40.0 + idx as f32 * 38.0;
                    if cp.y >= ry && cp.y <= ry + 32.0 {
                        if lmb_just {
                            gear_ui.selected_row = idx;
                            mouse_equip = true;
                        } else if rmb_just {
                            gear_ui.selected_row = idx;
                            mouse_unequip = true;
                        }
                    }
                }
            }
            if keys.just_pressed(KeyCode::ArrowDown) {
                gear_ui.selected_row = (gear_ui.selected_row + 1) % 6;
            } else if keys.just_pressed(KeyCode::ArrowUp) {
                gear_ui.selected_row = (gear_ui.selected_row + 5) % 6;
            } else if keys.just_pressed(KeyCode::Enter) || mouse_equip {
                // Equip / swap from held hotbar slot (or toggle NVG).
                let action_kind = match gear_ui.selected_row {
                    0 => GEAR_ACTION_EQUIP_HELMET,
                    1 => GEAR_ACTION_EQUIP_VEST,
                    2 => GEAR_ACTION_SWAP_FRONT_PLATE,
                    3 => GEAR_ACTION_SWAP_BACK_PLATE,
                    4 => GEAR_ACTION_EQUIP_BACKPACK,
                    _ => GEAR_ACTION_TOGGLE_NVG,
                };
                let param_a = if action_kind == GEAR_ACTION_TOGGLE_NVG {
                    0
                } else {
                    held_slot
                };
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::GearActionRequest(GearActionRequestMsg {
                        action_kind,
                        param_a,
                        param_b: 0,
                        flags: 0,
                    }),
                );
                sound_requests.write(PlaySoundRequest {
                    relative_path: "gear/plate_slide_ceramic_1.ogg".to_owned(),
                });
            } else if keys.just_pressed(KeyCode::Backspace)
                || keys.just_pressed(KeyCode::Space)
                || mouse_unequip
            {
                // Unequip / remove plate.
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
                .map(|b| usize::from(b.capacity.clamp(6, 30)))
                .unwrap_or(18);
            let cols = 6usize;
            let cell = 76.0_f32;
            let gap = 6.0_f32;
            let pw = cols as f32 * (cell + gap) + 24.0;
            let ox = (win_w - pw) * 0.5;
            let oy = 20.0;
            let mut mouse_take = false;
            let mut mouse_deposit = false;
            if let Some(cp) = cursor_px {
                for slot in 0..cap {
                    let r = slot / cols;
                    let c = slot % cols;
                    let sx = ox + 12.0 + c as f32 * (cell + gap);
                    let sy = oy + 36.0 + r as f32 * (38.0 + gap);
                    if cp.x >= sx && cp.x <= sx + cell && cp.y >= sy && cp.y <= sy + 38.0 {
                        if lmb_just {
                            gear_ui.selected_bp_slot = slot;
                            mouse_take = true;
                        } else if rmb_just {
                            gear_ui.selected_bp_slot = slot;
                            mouse_deposit = true;
                        }
                    }
                }
            }
            if keys.just_pressed(KeyCode::ArrowRight) {
                gear_ui.selected_bp_slot = (gear_ui.selected_bp_slot + 1) % cap;
            } else if keys.just_pressed(KeyCode::ArrowLeft) {
                gear_ui.selected_bp_slot = (gear_ui.selected_bp_slot + cap - 1) % cap;
            } else if keys.just_pressed(KeyCode::ArrowDown) {
                gear_ui.selected_bp_slot = (gear_ui.selected_bp_slot + cols) % cap;
            } else if keys.just_pressed(KeyCode::ArrowUp) {
                gear_ui.selected_bp_slot = (gear_ui.selected_bp_slot + cap - cols.min(cap)) % cap;
            } else if (keys.just_pressed(KeyCode::Enter) && shift) || mouse_deposit {
                // Deposit held hotbar slot -> backpack (`flags = 0`).
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::GearActionRequest(GearActionRequestMsg {
                        action_kind: GEAR_ACTION_BACKPACK_MOVE,
                        param_a: held_slot,
                        param_b: gear_ui.selected_bp_slot.min(29) as u8,
                        flags: 0, // inv -> bp
                    }),
                );
            } else if keys.just_pressed(KeyCode::Enter) || mouse_take {
                // Take backpack slot -> held hotbar slot (`flags = 1`).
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
            }
            // Click directly on a slot row in the callout panel to select it.
            if lmb_just && let Some(pos) = cursor_px {
                let pw = 296.0_f32;
                let ph = 198.0_f32;
                let ox = win_w - pw - 28.0;
                let oy = win_h * 0.5 - ph * 0.5;
                if pos.x >= ox + 8.0 && pos.x <= ox + pw - 8.0 {
                    for idx in 0..5u8 {
                        let ry = oy + 36.0 + f32::from(idx) * 24.0;
                        if pos.y >= ry - 2.0 && pos.y <= ry + 20.0 {
                            gear_ui.customize_slot = idx;
                            break;
                        }
                    }
                }
            }
            let candidates = active_weapon_state(&world_state, &guard.inf)
                .zip(guard.catalog.as_deref())
                .map(|(ws, cat)| {
                    bag.compatible_attachments(cat, &ws.weapon_id, gear_ui.customize_slot)
                })
                .unwrap_or_default();
            gear_ui.customize_candidate_count = candidates.len();
            if !candidates.is_empty() {
                let mut cur_pos = candidates
                    .iter()
                    .position(|(slot, _)| *slot == gear_ui.customize_candidate_slot)
                    .unwrap_or(0);
                if keys.just_pressed(KeyCode::ArrowRight) {
                    cur_pos = (cur_pos + 1) % candidates.len();
                } else if keys.just_pressed(KeyCode::ArrowLeft) {
                    cur_pos = (cur_pos + candidates.len() - 1) % candidates.len();
                }
                gear_ui.customize_candidate_slot = candidates[cur_pos].0;
                gear_ui.customize_candidate_name = candidates[cur_pos].1.clone();
            } else {
                gear_ui.customize_candidate_name.clear();
            }
            if (keys.just_pressed(KeyCode::Enter) || lmb_just) && !candidates.is_empty() {
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::WeaponAttachSwapRequest(WeaponAttachSwapRequestMsg {
                        weapon_slot: held_slot,
                        slot_kind: gear_ui.customize_slot,
                        target_inv_slot: gear_ui.customize_candidate_slot as i8,
                    }),
                );
                sound_requests.write(PlaySoundRequest {
                    relative_path: "weapon/attach_click.ogg".to_owned(),
                });
            } else if keys.just_pressed(KeyCode::Backspace) || rmb_just {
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
            if let Some((mag_slot, box_slot)) =
                active_mag_pack(&world_state, &gear_ui).map(|m| (m.mag_slot, m.box_slot))
            {
                if keys.just_pressed(KeyCode::Tab) {
                    let mut next = (gear_ui.mag_pack_candidate_box_slot + 1) % 36;
                    if next == mag_slot {
                        next = (next + 1) % 36;
                    }
                    gear_ui.mag_pack_candidate_box_slot = next;
                    let _ = send_sector0_client_message(
                        &mut conn,
                        &ClientMessage::MagPackAction(MagPackActionMsg {
                            op: 2, // SwitchBoxSlot
                            mag_slot,
                            box_slot: next,
                        }),
                    );
                    sound_requests.write(PlaySoundRequest {
                        relative_path: "weapon/ammo_box_open.ogg".to_owned(),
                    });
                } else if keys.just_pressed(KeyCode::Space)
                    || keys.just_pressed(KeyCode::Enter)
                    || lmb_just
                {
                    let _ = send_sector0_client_message(
                        &mut conn,
                        &ClientMessage::MagPackAction(MagPackActionMsg {
                            op: 3, // LoadOne
                            mag_slot,
                            box_slot,
                        }),
                    );
                    sound_requests.write(PlaySoundRequest {
                        relative_path: "weapon/mag_load_click.ogg".to_owned(),
                    });
                } else if keys.just_pressed(KeyCode::Backspace) || rmb_just {
                    let _ = send_sector0_client_message(
                        &mut conn,
                        &ClientMessage::MagPackAction(MagPackActionMsg {
                            op: 4, // UnloadOne
                            mag_slot,
                            box_slot,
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
    fn only_a_matching_inventory_delta_confirms_the_swap() {
        let t = Tray::open(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets"))
            .unwrap();
        let mut stock = Stock::default();
        stock.counts[0] = 1;
        let req = Receipt {
            catalog: t.catalog,
            next: Load {
                battery: true,
                item: None,
            },
            before: stock,
            until: 2.5,
        };
        assert!(!req.accepted(Load::default(), stock));
        stock.counts[1] = 1;
        assert!(!req.accepted(Load::default(), stock));
        stock.counts[0] = 0;
        assert!(req.accepted(Load::default(), stock));
    }

    #[test]
    fn sample_gear_preview_populates_plate_carrier_backpack_and_mag_pack() {
        let p = sample_qa_gear_preview();
        let g = p.gear.expect("gear");
        assert!((f32::from(g.total_gear_kg_q) * 0.01 - 18.4).abs() < 0.01);
        assert_eq!(p.backpack.expect("bp").slots.len(), 4);
        assert_eq!(p.mag_pack.expect("mp").mag_rounds.len(), 19);
    }

    #[test]
    fn mag_packing_panel_never_stays_open_without_active_session_or_reopens_after_close() {
        let mut gear = GearUiState::default();
        let mut world = Sector0ClientWorldState::default();

        // No server session -> invisible MagPacking must immediately close.
        gear.active_panel = GearPanelKind::MagPacking;
        reconcile_gear_panel_state(&mut gear, &world, true);
        assert_eq!(gear.active_panel, GearPanelKind::None);

        // Rising edge from server opens MagPacking cleanly.
        let mut sess = sample_qa_gear_preview().mag_pack.unwrap();
        world.mag_pack = Some(sess.clone());
        reconcile_gear_panel_state(&mut gear, &world, false);
        assert_eq!(gear.active_panel, GearPanelKind::MagPacking);

        // Closing locally must NOT immediately re-open while stale server packet is still in flight.
        gear.active_panel = GearPanelKind::None;
        reconcile_gear_panel_state(&mut gear, &world, false);
        assert_eq!(gear.active_panel, GearPanelKind::None);

        // Server ending session closes MagPacking automatically.
        gear.active_panel = GearPanelKind::MagPacking;
        sess.active = false;
        world.mag_pack = Some(sess);
        reconcile_gear_panel_state(&mut gear, &world, false);
        assert_eq!(gear.active_panel, GearPanelKind::None);

        // Switching away from firearm closes live WeaponCustomize; QA preview stays intact.
        gear.active_panel = GearPanelKind::WeaponCustomize;
        reconcile_gear_panel_state(&mut gear, &world, false);
        assert_eq!(gear.active_panel, GearPanelKind::None);

        gear.qa = sample_qa_gear_preview();
        gear.active_panel = GearPanelKind::MagPacking;
        reconcile_gear_panel_state(&mut gear, &world, false);
        assert_eq!(gear.active_panel, GearPanelKind::MagPacking);
    }
}
