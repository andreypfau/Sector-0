use std::collections::HashSet;
use std::sync::{OnceLock, RwLock};

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};
use mcrs_minecraft_client_world::joined_game::JoinedGame;
use mcrs_minecraft_client_world::player::Player;
use mcrs_minecraft_client_world::screen::Screen;
use mcrs_minecraft_engine_item::Selected;
use mcrs_minecraft_gui_screen::ScreenStack;
use mcrs_minecraft_nbt::tag::NbtTag;
use mcrs_minecraft_network::client::ClientConnection;
use sector0_protocol::ClientMessage;
use sector0_protocol::messages::{
    BackpackContentsSyncMsg, BackpackSlotEntry, GEAR_ACTION_BACKPACK_MOVE,
    GEAR_ACTION_CLOSE_BACKPACK, GEAR_ACTION_EQUIP_BACKPACK, GEAR_ACTION_EQUIP_HELMET,
    GEAR_ACTION_EQUIP_VEST, GEAR_ACTION_NONE, GEAR_ACTION_OPEN_BACKPACK,
    GEAR_ACTION_REMOVE_BACK_PLATE,
    GEAR_ACTION_REMOVE_FRONT_PLATE, GEAR_ACTION_SWAP_BACK_PLATE, GEAR_ACTION_SWAP_FRONT_PLATE,
    GEAR_ACTION_TOGGLE_NVG, GEAR_ACTION_UNEQUIP_BACKPACK, GEAR_ACTION_UNEQUIP_HELMET,
    GEAR_ACTION_UNEQUIP_VEST, GEAR_FLAG_NVG_ACTIVE, GearActionRequestMsg, MagPackActionMsg,
    MagPackSessionSyncMsg, PlayerGearSyncMsg, WeaponActionRequestMsg, WeaponAttachSwapRequestMsg,
};

use super::bench::tray::{Load, Stock, Tray};
use crate::audio::PlaySoundRequest;
use crate::infantry::catalog::WeaponRenderSpec;
use crate::infantry::control::active_weapon_state;
use crate::infantry::state::{InfantryControlState, ViewmodelPose, weapon_1p_scale};
use crate::protocol_bridge::{Sector0ClientWorldState, send_sector0_client_message};
use crate::render::viewmodel_pass::reverse_z_perspective_rh;
use crate::tactical::UiRect;
use crate::tactical::artillery::ArtilleryMapState;
use crate::tactical::radio_ew::RadioEwState;
use crate::tactical::uav::UavControlState;
use crate::vehicle::control::VehicleControlState;

pub const CUSTOMIZE_FOOTER_RU: &str =
    "[F / КОЛЁСИКО] СМЕНИТЬ   [SHIFT+F] НАЗАД   [TAB / КЛИК] СЛОТ   [C] ВЫХОД";

/// One selectable entry in the diegetic 3D weapon customization strip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomizeSlotOption {
    pub label_ru: String,
    pub item_id: String,
    /// `-1` = detach, `0..=35` = inventory slot, `<= -2` = Creative catalog index `(-(slot + 2))`.
    pub target_inv_slot: i8,
    pub equipped: bool,
    pub mag_rounds: Option<u8>,
}

/// Shared floating card & tile layout for both LMB hit-testing (`gear_ui.rs`) and `hud_draw.rs`.
#[derive(Clone, Debug)]
pub struct CustomizeCardLayout {
    pub card_rect: UiRect,
    pub tile_rects: Vec<UiRect>,
    pub visible_start: usize,
    pub clamped_tip_x: f32,
    pub pointer_h: f32,
    pub scale: f32,
    pub pad_x: f32,
    pub hdr_y: f32,
    pub name_y: f32,
    pub footer_y: f32,
    pub font_hdr: f32,
    pub font_name: f32,
    pub font_footer: f32,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CustomizeHudSnapshot {
    pub active: bool,
    pub slot: u8,
    pub options: Vec<CustomizeSlotOption>,
    pub active_idx: usize,
    pub slot_anchors: [Option<[f32; 2]>; 5],
    pub viewport_px: [f32; 2],
    pub cursor_px: Option<Vec2>,
    pub mag_rounds: u8,
    pub mag_cap: u8,
    pub elapsed_s: f32,
}

static LIVE_CUSTOMIZE_HUD: OnceLock<RwLock<CustomizeHudSnapshot>> = OnceLock::new();

fn live_customize_lock() -> &'static RwLock<CustomizeHudSnapshot> {
    LIVE_CUSTOMIZE_HUD.get_or_init(|| RwLock::new(CustomizeHudSnapshot::default()))
}

pub(crate) fn publish_customize_hud_snapshot(snap: CustomizeHudSnapshot) {
    if let Ok(mut guard) = live_customize_lock().write() {
        *guard = snap;
    }
}

pub(crate) fn clear_customize_hud_snapshot() {
    if let Ok(mut guard) = live_customize_lock().write()
        && guard.active
    {
        *guard = CustomizeHudSnapshot::default();
    }
}

#[must_use]
pub(crate) fn live_customize_hud_snapshot() -> CustomizeHudSnapshot {
    live_customize_lock()
        .read()
        .map(|g| g.clone())
        .unwrap_or_default()
}

/// Russian header title for each weapon customization slot (`0..=4`).
#[must_use]
pub fn customize_slot_name_ru(slot_kind: u8) -> &'static str {
    match slot_kind {
        0 => "ПРИЦЕЛ",
        1 => "ДУЛЬНОЕ УСТРОЙСТВО",
        2 => "ПОДСТВОЛ / РУКОЯТЬ",
        3 => "ТАКТ. БЛОК",
        4 => "МАГАЗИН",
        _ => "СЛОТ",
    }
}

/// Russian label for the empty / detach tile of a customization slot.
#[must_use]
pub fn customize_empty_label_ru(slot_kind: u8) -> &'static str {
    match slot_kind {
        0 => "ШТАТНАЯ МЕХАНИКА",
        4 => "СНЯТЬ МАГАЗИН",
        _ => "ПУСТО",
    }
}

/// Localized Russian display name for a weapon attachment or magazine ID (using HUD bitmap-safe chars).
#[must_use]
pub fn attachment_name_ru(id: &str) -> String {
    match id {
        "" => "ПУСТО".to_owned(),
        "optic_1p87" => "1П87 (ВАЛДАЙ)".to_owned(),
        "optic_eotech_exps3" => "EOTECH EXPS3-0".to_owned(),
        "optic_1p78_kashtan" => "1П78-1 КАШТАН 2.8X".to_owned(),
        "optic_acog_ta31" => "ACOG TA31F 4X".to_owned(),
        "optic_pm2_8x" => "S-B PM II 8X".to_owned(),
        "optic_pso1_4x" => "ПСО-1М2 4X".to_owned(),
        "muzzle_ak12_brake" => "ДТК АК-12".to_owned(),
        "muzzle_ak12_suppressor" => "ГЛУШИТЕЛЬ ТГП-А".to_owned(),
        "muzzle_m4_sf3p" => "SUREFIRE SF3P".to_owned(),
        "muzzle_socom556_rc2" => "SOCOM556-RC2".to_owned(),
        "muzzle_awm_brake" => "ДТК AWM .338".to_owned(),
        "muzzle_awm_suppressor" => "ГЛУШИТЕЛЬ AWM .338".to_owned(),
        "muzzle_svds_flash" => "ПЛАМЕГАСИТЕЛЬ СВДС".to_owned(),
        "muzzle_pistol_9mm_supp" => "ГЛУШИТЕЛЬ 9X19".to_owned(),
        "grip_rk1_vert" => "ЗЕНИТКА РК-1".to_owned(),
        "grip_afg2_angled" => "MAGPUL AFG-2".to_owned(),
        "tac_perst4" => "ЛЦУ ПЕРСТ-4".to_owned(),
        "tac_peq15" => "AN/PEQ-15".to_owned(),
        "tac_klesh2ps" => "ФОНАРЬ КЛЕЩ-2ПС".to_owned(),
        "mag_ak12_30" => "МАГАЗИН АК-12 (30)".to_owned(),
        "mag_ak_6l31_60" => "МАГАЗИН 6Л31 (60)".to_owned(),
        "mag_pmag_30" => "PMAG GEN M3 (30)".to_owned(),
        "mag_surefire_60" => "SUREFIRE MAG5 (60)".to_owned(),
        "mag_awm_5" => "МАГАЗИН AWM (5)".to_owned(),
        "mag_svds_10" => "МАГАЗИН СВДС (10)".to_owned(),
        "mag_glock_17" => "МАГАЗИН GLOCK 17 (17)".to_owned(),
        "mag_deagle_7" => "МАГАЗИН DEAGLE (7)".to_owned(),
        "mag_shotgun_tube_8" => "ПОДСТВ. МАГАЗИН 12/70 (8)".to_owned(),
        "mag_saiga12_8" => "МАГАЗИН САЙГА-12 (8)".to_owned(),
        other => other.replace('_', " ").to_ascii_uppercase(),
    }
}

/// Projects the 5 firearm attachment slot anchors (`Optic, Muzzle, Underbarrel, TacticalSide, Mag`)
/// from the live 1P `ViewmodelPose` into screen-space pixels using the exact same 70° reverse-Z
/// perspective and `YXZ` weapon transform as `viewmodel_pass.rs`.
#[must_use]
pub fn project_weapon_customize_slots(
    pose: ViewmodelPose,
    render_spec: &WeaponRenderSpec,
    scale_1p: f32,
    viewport_w: f32,
    viewport_h: f32,
) -> [Option<[f32; 2]>; 5] {
    if !viewport_w.is_finite()
        || !viewport_h.is_finite()
        || viewport_w < 1.0
        || viewport_h < 1.0
        || !scale_1p.is_finite()
        || scale_1p <= 0.0
        || !pose.pos_m.is_finite()
        || !pose.rot_deg.is_finite()
    {
        return [None; 5];
    }
    let aspect = (viewport_w / viewport_h).clamp(0.25, 6.0);
    let proj = reverse_z_perspective_rh(70.0_f32.to_radians(), aspect, 0.03);
    let weapon_rot = glam::Quat::from_euler(
        glam::EulerRot::YXZ,
        pose.rot_deg.y.to_radians(),
        pose.rot_deg.x.to_radians(),
        pose.rot_deg.z.to_radians(),
    );
    let weapon_model = glam::Mat4::from_scale_rotation_translation(
        glam::Vec3::splat(scale_1p),
        weapon_rot,
        pose.pos_m,
    );
    let upm = if render_spec.units_per_meter.is_finite() {
        render_spec.units_per_meter.max(1.0)
    } else {
        32.0
    };
    let anchors = [
        render_spec.anchors.slot_optic,
        render_spec.anchors.slot_muzzle,
        render_spec.anchors.slot_underbarrel,
        render_spec.anchors.slot_tactical_side,
        render_spec.anchors.slot_mag,
    ];
    anchors.map(|a_u| {
        if !a_u.iter().all(|v| v.is_finite()) {
            return None;
        }
        let local_m = glam::Vec3::new(-a_u[0] / upm, a_u[1] / upm, a_u[2] / upm);
        let cam_p = weapon_model.transform_point3(local_m);
        if !cam_p.is_finite() || cam_p.z >= -0.04 {
            return None;
        }
        let clip = proj * cam_p.extend(1.0);
        if !clip.is_finite() || clip.w.abs() <= 1e-5 {
            return None;
        }
        let ndc_x = clip.x / clip.w;
        let ndc_y = clip.y / clip.w;
        if !ndc_x.is_finite() || !ndc_y.is_finite() {
            return None;
        }
        let sx = (ndc_x * 0.5 + 0.5) * viewport_w;
        let sy = (0.5 - ndc_y * 0.5) * viewport_h;
        (sx.is_finite() && sy.is_finite()).then_some([sx, sy])
    })
}

/// Builds the unified option list `(options, active_idx)` for the active customization slot.
///
/// Order:
/// 1. `∅` detach option (`target_inv_slot = -1`).
/// 2. In Creative mode: all compatible catalog attachments sorted deterministically by `att.id`
///    (matching server `weapon_plugin.rs`) with `target_inv_slot = -(cat_idx as i8 + 2)` (or the
///    matching inventory slot when carried and not equipped), deduplicated cleanly.
/// 3. In Survival mode: currently equipped attachment (if any) followed by compatible inventory items.
#[must_use]
pub fn build_customize_slot_options(
    catalog: Option<&sector0_weapons::WeaponCatalog>,
    weapon_id: &str,
    slot_kind: u8,
    equipped_id: &str,
    equipped_mag_rounds: u8,
    inv_items: &[(u8, String, Option<u8>)],
    is_creative: bool,
) -> (Vec<CustomizeSlotOption>, usize) {
    let mut options = Vec::new();
    options.push(CustomizeSlotOption {
        label_ru: customize_empty_label_ru(slot_kind).to_owned(),
        item_id: String::new(),
        target_inv_slot: -1,
        equipped: equipped_id.is_empty(),
        mag_rounds: None,
    });

    let slot_enum = sector0_weapons::AttachSlotKind::from_wire_tag(slot_kind);
    let compatible: Vec<&sector0_weapons::AttachmentDef> = match (catalog, slot_enum) {
        (Some(cat), Some(slot)) => cat
            .weapon(weapon_id)
            .map(|w| {
                let iface = w.slot_interfaces.for_slot(slot);
                let mut list: Vec<&sector0_weapons::AttachmentDef> = cat
                    .attachments
                    .iter()
                    .filter(|att| att.slot == slot && att.mount_interface == iface)
                    .collect();
                list.sort_by(|a, b| a.id.cmp(&b.id));
                list
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    };

    if is_creative {
        let mut placed_equipped = equipped_id.is_empty();
        for (cat_idx, att) in compatible.iter().enumerate() {
            if cat_idx > 120 {
                break;
            }
            let is_eq = !equipped_id.is_empty() && att.id == equipped_id;
            if is_eq {
                placed_equipped = true;
            }
            let inv_match = (!is_eq)
                .then(|| inv_items.iter().find(|(_, id, _)| id == &att.id))
                .flatten();
            let target_inv_slot = inv_match.map_or(-(cat_idx as i8 + 2), |(s, _, _)| *s as i8);
            let mag_rounds = if slot_kind == 4 {
                if is_eq {
                    Some(equipped_mag_rounds)
                } else if let Some((_, _, r)) = inv_match {
                    *r
                } else {
                    Some(att.capacity)
                }
            } else {
                None
            };
            options.push(CustomizeSlotOption {
                label_ru: attachment_name_ru(&att.id),
                item_id: att.id.clone(),
                target_inv_slot,
                equipped: is_eq,
                mag_rounds,
            });
        }
        if !placed_equipped {
            options.push(CustomizeSlotOption {
                label_ru: attachment_name_ru(equipped_id),
                item_id: equipped_id.to_owned(),
                target_inv_slot: -1,
                equipped: true,
                mag_rounds: (slot_kind == 4).then_some(equipped_mag_rounds),
            });
        }
    } else {
        let mut seen: HashSet<String> = HashSet::new();
        if !equipped_id.is_empty() {
            seen.insert(equipped_id.to_owned());
            options.push(CustomizeSlotOption {
                label_ru: attachment_name_ru(equipped_id),
                item_id: equipped_id.to_owned(),
                target_inv_slot: -1,
                equipped: true,
                mag_rounds: (slot_kind == 4).then_some(equipped_mag_rounds),
            });
        }
        for (inv_slot, item_id, rounds) in inv_items {
            if slot_kind != 4 && !seen.insert(item_id.clone()) {
                continue;
            }
            options.push(CustomizeSlotOption {
                label_ru: attachment_name_ru(item_id),
                item_id: item_id.clone(),
                target_inv_slot: *inv_slot as i8,
                equipped: false,
                mag_rounds: if slot_kind == 4 { *rounds } else { None },
            });
        }
    }

    let active_idx = options.iter().position(|o| o.equipped).unwrap_or(0);
    (options, active_idx)
}

/// Returns the next option to immediately equip/detach when cycling by `step_dir` (`+1` or `-1`).
#[must_use]
pub fn next_customize_cycle_option(
    options: &[CustomizeSlotOption],
    active_idx: usize,
    step_dir: i32,
) -> Option<&CustomizeSlotOption> {
    if options.len() <= 1 {
        return None;
    }
    let cur = active_idx.min(options.len() - 1);
    let next = if step_dir >= 0 {
        (cur + 1) % options.len()
    } else {
        (cur + options.len() - 1) % options.len()
    };
    if next == cur {
        return None;
    }
    options.get(next)
}

/// Computes the floating 3D-anchored customization card & tile hitboxes (shared by input + renderer).
#[must_use]
pub fn compute_customize_card_layout(
    w: f32,
    h: f32,
    slot_kind: u8,
    active_name: &str,
    options: &[CustomizeSlotOption],
    active_idx: usize,
    anchor: Option<[f32; 2]>,
) -> CustomizeCardLayout {
    let safe_w = if w.is_finite() { w.max(160.0) } else { 1280.0 };
    let safe_h = if h.is_finite() { h.max(160.0) } else { 720.0 };
    let scale = (safe_h / 720.0).clamp(1.0, 1.45);
    let pad_x = (14.0 * scale).round();
    let pad_y = (10.0 * scale).round();
    let base_tile = (36.0 * scale).round();
    let tile_gap = (7.0 * scale).round();
    let font_hdr = 1.45 * scale;
    let font_name = 1.55 * scale;
    let font_footer = 1.10 * scale;

    let max_tiles = 8usize;
    let count = options.len();
    let vis_count = count.min(max_tiles);
    let visible_start = if count <= max_tiles {
        0
    } else {
        let half = max_tiles / 2;
        active_idx
            .saturating_sub(half)
            .min(count.saturating_sub(max_tiles))
    };

    let slot_title = customize_slot_name_ru(slot_kind);
    let counter = format!("{}/{}", active_idx + 1, count.max(1));
    let hdr_w = (slot_title.chars().count() as f32 + counter.chars().count() as f32)
        * 6.0
        * font_hdr
        + 28.0 * scale;
    let name_w = active_name.chars().count() as f32 * 6.0 * font_name;
    let raw_tiles_w = if vis_count == 0 {
        base_tile
    } else {
        vis_count as f32 * base_tile + (vis_count - 1) as f32 * tile_gap
    };
    let footer_w = CUSTOMIZE_FOOTER_RU.chars().count() as f32 * 6.0 * font_footer;
    let content_w = hdr_w.max(name_w).max(raw_tiles_w).max(footer_w);

    let margin = (12.0 * scale).round();
    let max_card_w = (safe_w - margin * 2.0).max(120.0);
    let card_w = (content_w + pad_x * 2.0)
        .max((280.0 * scale).round())
        .min(max_card_w);

    let inner_avail = (card_w - pad_x * 2.0).max(24.0);
    let tile_size = if vis_count > 0 && raw_tiles_w > inner_avail {
        ((inner_avail - (vis_count - 1) as f32 * tile_gap) / vis_count as f32)
            .clamp(16.0, base_tile)
    } else {
        base_tile
    };

    let hdr_h = (15.0 * scale).round();
    let name_h = (18.0 * scale).round();
    let footer_h = (13.0 * scale).round();
    let row_gap = (7.0 * scale).round();
    let card_h =
        pad_y * 2.0 + hdr_h + row_gap + name_h + row_gap + tile_size + row_gap + footer_h;
    let pointer_h = (10.0 * scale).round();

    let (tip_x, tip_y) = match anchor {
        Some([ax, ay]) if ax.is_finite() && ay.is_finite() => {
            (ax.clamp(margin, safe_w - margin), ay - 18.0 * scale)
        }
        _ => (safe_w * 0.5, safe_h * 0.50),
    };
    let x0 = (tip_x - card_w * 0.5).clamp(margin, (safe_w - card_w - margin).max(margin));
    let y0 = (tip_y - pointer_h - card_h)
        .clamp(margin, (safe_h - card_h - pointer_h - margin).max(margin));
    let tip_inset = (16.0 * scale).min(card_w * 0.4);
    let clamped_tip_x = tip_x.clamp(
        x0 + tip_inset,
        (x0 + card_w - tip_inset).max(x0 + tip_inset),
    );

    let hdr_y = y0 + pad_y;
    let name_y = hdr_y + hdr_h + row_gap;
    let tiles_y = name_y + name_h + row_gap;
    let footer_y = tiles_y + tile_size + row_gap;

    let mut tile_rects = Vec::with_capacity(vis_count);
    for i in 0..vis_count {
        tile_rects.push(UiRect::new(
            x0 + pad_x + i as f32 * (tile_size + tile_gap),
            tiles_y,
            tile_size,
            tile_size,
        ));
    }

    CustomizeCardLayout {
        card_rect: UiRect::new(x0, y0, card_w, card_h),
        tile_rects,
        visible_start,
        clamped_tip_x,
        pointer_h,
        scale,
        pad_x,
        hdr_y,
        name_y,
        footer_y,
        font_hdr,
        font_name,
        font_footer,
    }
}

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
    /// Unified option list for the active customization slot (detach + inventory + Creative catalog).
    pub customize_options: Vec<CustomizeSlotOption>,
    /// Index of the currently equipped option inside `customize_options`.
    pub customize_active_idx: usize,
    /// Live 3D screen-projected coordinates of the 5 weapon attachment slots in physical pixels.
    pub customize_slot_anchors: [Option<[f32; 2]>; 5],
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
            Option<&'static mcrs_minecraft_game_mode::PlayerGameMode>,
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
    pub(crate) fn held_gear_equip_action(
        &self,
        held_slot: u8,
    ) -> Option<(u8, &'static str, &'static str)> {
        let (slots, _, _) = self.player.iter().next()?;
        let entity = slots.get(usize::from(held_slot))?;
        let (cd, _) = self.items.get(entity).ok()?;
        let item_id = cd.0.get_string("sector0_item_id")?;
        gear_equip_action_for_held_item(item_id)
    }

    pub(crate) fn is_creative(&self) -> bool {
        self.player.iter().next().is_some_and(|(_, abilities, gm)| {
            gm.is_some_and(|m| m.0 == mcrs_minecraft_game_mode::GameMode::Creative)
                || abilities.is_some_and(|a| a.instant_build)
        })
    }

    pub(crate) fn compatible_inventory_attachments(
        &self,
        catalog: &crate::infantry::catalog::ClientWeaponCatalog,
        weapon_id: &str,
        slot_kind: u8,
    ) -> Vec<(u8, String, Option<u8>)> {
        let Some(slot) = sector0_weapons::AttachSlotKind::from_wire_tag(slot_kind) else {
            return Vec::new();
        };
        let Some(weapon) = catalog.weapon_def(weapon_id) else {
            return Vec::new();
        };
        let iface = weapon.slot_interfaces.for_slot(slot);
        let Ok((slots, _, _)) = self.player.single() else {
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
                let mag_rounds = if slot == sector0_weapons::AttachSlotKind::Mag {
                    let count = if let Some(NbtTag::ByteArray(bytes)) =
                        cd.0.get("sector0_mag_rounds")
                    {
                        bytes.iter().filter(|&&b| b > 0).count().min(255) as u8
                    } else if let Some(r) = cd.0.get_int("sector0_mag_rounds") {
                        r.clamp(0, 255) as u8
                    } else if let Some(r) = cd.0.get_int("sector0_ammo_count") {
                        r.clamp(0, 255) as u8
                    } else {
                        att.capacity
                    };
                    Some(count)
                } else {
                    None
                };
                out.push((idx as u8, att.id.clone(), mag_rounds));
            }
        }
        out
    }

    fn stock(&self, catalog: &super::bench::tray::Catalog) -> Stock {
        let mut stock = Stock::default();
        let Some((slots, abilities, _)) = self.player.iter().next() else {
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

/// Maps a held `sector0_item_id` to `(gear_action_kind, sound_path, toast_ru)` for direct
/// on-foot RMB equipping of wearable helmets, vests, and backpacks. Plates and non-gear items
/// return `None` so weapons, UAVs, medical items, and plate carrier swaps (`G`) stay unaffected.
#[must_use]
pub fn gear_equip_action_for_held_item(
    item_id: &str,
) -> Option<(u8, &'static str, &'static str)> {
    let spec = sector0_medical::armor_hook::lookup_gear_spec(item_id)?;
    match spec.kind {
        sector0_medical::armor_hook::GearItemKind::Helmet => Some((
            GEAR_ACTION_EQUIP_HELMET,
            "gear/helmet_buckle_1.ogg",
            "НАДЕВАНИЕ ШЛЕМА...",
        )),
        sector0_medical::armor_hook::GearItemKind::Vest => Some((
            GEAR_ACTION_EQUIP_VEST,
            "gear/vest_velcro_1.ogg",
            "НАДЕВАНИЕ БРОНЕЖИЛЕТА...",
        )),
        sector0_medical::armor_hook::GearItemKind::Backpack => Some((
            GEAR_ACTION_EQUIP_BACKPACK,
            "gear/backpack_zip_open_1.ogg",
            "НАДЕВАНИЕ РЮКЗАКА...",
        )),
        sector0_medical::armor_hook::GearItemKind::Plate => None,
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
    window_q: Query<(&Window, &CursorOptions), With<PrimaryWindow>>,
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
        clear_customize_hud_snapshot();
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
        clear_customize_hud_snapshot();
        return;
    }
    guard.inf.customize_open = gear_ui.active_panel == GearPanelKind::WeaponCustomize;
    if gear_ui.active_panel == GearPanelKind::WeaponCustomize {
        guard.inf.customize_slot = gear_ui.customize_slot;
    } else {
        clear_customize_hud_snapshot();
    }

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
            .is_none_or(|(w, _)| !view.update(w, &buttons, turns, time.delta_secs()))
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

    let local_id = joined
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
        if opening {
            guard.inf.customize_slot = gear_ui.customize_slot;
        } else {
            clear_customize_hud_snapshot();
        }
        sound_requests.write(PlaySoundRequest {
            relative_path: "weapon/attach_click.ogg".to_owned(),
        });
        return;
    }

    if !gear_ui.is_open() {
        let cursor_grabbed = window_q
            .iter()
            .next()
            .is_some_and(|(w, c)| w.focused && c.grab_mode != CursorGrabMode::None);
        let gear_busy = active_local_gear(&world_state, &gear_ui, local_id)
            .is_some_and(|g| g.active_action_kind != GEAR_ACTION_NONE);
        if cursor_grabbed
            && !has_active_weapon
            && !gear_busy
            && guard.inf.using.is_none()
            && guard.inf.parkour.is_none()
            && guard.inf.roll.is_none()
            && buttons.just_pressed(MouseButton::Right)
            && let Some((action_kind, sound_path, toast_ru)) =
                bag.held_gear_equip_action(held_slot)
            && let Some(mut conn) = connections.iter_mut().next()
        {
            let _ = send_sector0_client_message(
                &mut conn,
                &ClientMessage::GearActionRequest(GearActionRequestMsg {
                    action_kind,
                    param_a: held_slot,
                    param_b: 0,
                    flags: 0,
                }),
            );
            sound_requests.write(PlaySoundRequest {
                relative_path: sound_path.to_owned(),
            });
            guard
                .inf
                .show_toast(toast_ru, [0.45, 0.92, 0.62, 1.0]);
        }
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
        clear_customize_hud_snapshot();
        return;
    }

    let Some(mut conn) = connections.iter_mut().next() else {
        return;
    };

    let (win_w, win_h, cursor_px) = window_q
        .iter()
        .next()
        .map(|(w, _)| {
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
            if keys.just_pressed(KeyCode::Tab) {
                gear_ui.customize_slot = if shift {
                    (gear_ui.customize_slot + 4) % 5
                } else {
                    (gear_ui.customize_slot + 1) % 5
                };
            } else if keys.just_pressed(KeyCode::ArrowDown) {
                gear_ui.customize_slot = (gear_ui.customize_slot + 1) % 5;
            } else if keys.just_pressed(KeyCode::ArrowUp) {
                gear_ui.customize_slot = (gear_ui.customize_slot + 4) % 5;
            } else if keys.just_pressed(KeyCode::Digit1) {
                gear_ui.customize_slot = 0;
            } else if keys.just_pressed(KeyCode::Digit2) {
                gear_ui.customize_slot = 1;
            } else if keys.just_pressed(KeyCode::Digit3) {
                gear_ui.customize_slot = 2;
            } else if keys.just_pressed(KeyCode::Digit4) {
                gear_ui.customize_slot = 3;
            } else if keys.just_pressed(KeyCode::Digit5) {
                gear_ui.customize_slot = 4;
            }

            let active_ws = active_weapon_state(&world_state, &guard.inf).cloned();
            let is_creative = bag.is_creative();
            let slot_anchors = active_ws
                .as_ref()
                .zip(guard.catalog.as_deref())
                .and_then(|(ws, cat)| {
                    let rs = cat.render_spec(&ws.weapon_id)?;
                    let scale_1p = weapon_1p_scale(&ws.weapon_id, cat);
                    Some(project_weapon_customize_slots(
                        guard.inf.viewmodel_pose,
                        rs,
                        scale_1p,
                        win_w,
                        win_h,
                    ))
                })
                .unwrap_or([None; 5]);

            let build_for_slot = |slot_idx: u8| -> (Vec<CustomizeSlotOption>, usize, String) {
                let Some(ref ws) = active_ws else {
                    let empty = customize_empty_label_ru(slot_idx).to_owned();
                    return (
                        vec![CustomizeSlotOption {
                            label_ru: empty.clone(),
                            item_id: String::new(),
                            target_inv_slot: -1,
                            equipped: true,
                            mag_rounds: None,
                        }],
                        0,
                        empty,
                    );
                };
                let eq_id = if slot_idx == 4 && !ws.mag_id.is_empty() {
                    ws.mag_id.as_str()
                } else {
                    ws.equipped_attachments
                        .get(usize::from(slot_idx))
                        .map_or("", String::as_str)
                };
                let inv_items = guard
                    .catalog
                    .as_deref()
                    .map(|cat| bag.compatible_inventory_attachments(cat, &ws.weapon_id, slot_idx))
                    .unwrap_or_default();
                let cat_ref = guard.catalog.as_deref().and_then(|c| c.catalog.as_ref());
                let (opts, act) = build_customize_slot_options(
                    cat_ref,
                    &ws.weapon_id,
                    slot_idx,
                    eq_id,
                    ws.mag_count,
                    &inv_items,
                    is_creative,
                );
                let mut active_name = if eq_id.is_empty() {
                    customize_empty_label_ru(slot_idx).to_owned()
                } else {
                    attachment_name_ru(eq_id)
                };
                if slot_idx == 4 && !eq_id.is_empty() && ws.mag_cap > 0 {
                    active_name = format!("{active_name} ({}/{})", ws.mag_count, ws.mag_cap);
                }
                (opts, act, active_name)
            };

            let (mut options, mut active_idx, active_name) =
                build_for_slot(gear_ui.customize_slot);
            let card = compute_customize_card_layout(
                win_w,
                win_h,
                gear_ui.customize_slot,
                &active_name,
                &options,
                active_idx,
                slot_anchors
                    .get(usize::from(gear_ui.customize_slot))
                    .copied()
                    .flatten(),
            );

            let mut swap_target: Option<i8> = None;

            // LMB: click a tile inside the floating card to immediately equip/detach,
            // or click any of the 5 projected 3D slot nodes on the held gun to switch slots.
            if lmb_just && let Some(pos) = cursor_px {
                let mut hit_tile = false;
                for (i, rect) in card.tile_rects.iter().enumerate() {
                    if rect.contains(pos) {
                        hit_tile = true;
                        if let Some(opt) = options.get(card.visible_start + i)
                            && !opt.equipped
                        {
                            swap_target = Some(opt.target_inv_slot);
                        }
                        break;
                    }
                }
                if !hit_tile && !card.card_rect.contains(pos) {
                    let hit_r = 18.0 * card.scale;
                    let picked_slot = slot_anchors
                        .iter()
                        .enumerate()
                        .filter_map(|(idx, a)| {
                            let [ax, ay] = (*a)?;
                            let d = (pos.x - ax).hypot(pos.y - ay);
                            (d.is_finite() && d <= hit_r).then_some((idx as u8, d))
                        })
                        .min_by(|a, b| a.1.total_cmp(&b.1))
                        .map(|(idx, _)| idx);
                    if let Some(new_slot) = picked_slot
                        && new_slot != gear_ui.customize_slot
                    {
                        gear_ui.customize_slot = new_slot;
                        let (new_opts, new_act, _) = build_for_slot(new_slot);
                        options = new_opts;
                        active_idx = new_act;
                        sound_requests.write(PlaySoundRequest {
                            relative_path: "radio/button_press.ogg".to_owned(),
                        });
                    }
                }
            }

            // Instant cycling matching Java WeaponCalloutRenderer:
            // F / Wheel Up / Right -> next option; Shift+F / Wheel Down / Left -> previous option.
            if swap_target.is_none() {
                let cycle_dir = if (keys.just_pressed(KeyCode::KeyF) && !shift)
                    || turns > 0.01
                    || keys.just_pressed(KeyCode::ArrowRight)
                {
                    1
                } else if (keys.just_pressed(KeyCode::KeyF) && shift)
                    || turns < -0.01
                    || keys.just_pressed(KeyCode::ArrowLeft)
                {
                    -1
                } else {
                    0
                };
                if cycle_dir != 0
                    && let Some(opt) = next_customize_cycle_option(&options, active_idx, cycle_dir)
                {
                    swap_target = Some(opt.target_inv_slot);
                } else if keys.just_pressed(KeyCode::Backspace) || rmb_just {
                    swap_target = Some(-1);
                }
            }

            if let Some(target_inv_slot) = swap_target {
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::WeaponAttachSwapRequest(WeaponAttachSwapRequestMsg {
                        weapon_slot: held_slot,
                        slot_kind: gear_ui.customize_slot,
                        target_inv_slot,
                    }),
                );
                sound_requests.write(PlaySoundRequest {
                    relative_path: if target_inv_slot == -1 {
                        "weapon/attach_detach.ogg".to_owned()
                    } else {
                        "weapon/attach_click.ogg".to_owned()
                    },
                });
            }

            // Keep legacy candidate fields populated & publish live snapshot for hud_draw.rs.
            let next_non_eq = options.iter().find(|o| !o.equipped && !o.item_id.is_empty());
            gear_ui.customize_candidate_count = options.len().saturating_sub(1);
            if let Some(cand) = next_non_eq {
                gear_ui.customize_candidate_slot = cand.target_inv_slot.max(0) as u8;
                gear_ui.customize_candidate_name.clone_from(&cand.label_ru);
            } else {
                gear_ui.customize_candidate_name.clear();
            }
            gear_ui.customize_options = options.clone();
            gear_ui.customize_active_idx = active_idx;
            gear_ui.customize_slot_anchors = slot_anchors;
            guard.inf.customize_slot = gear_ui.customize_slot;

            let (mag_rounds, mag_cap) = active_ws
                .as_ref()
                .map_or((0, 0), |ws| (ws.mag_count, ws.mag_cap));
            publish_customize_hud_snapshot(CustomizeHudSnapshot {
                active: true,
                slot: gear_ui.customize_slot,
                options,
                active_idx,
                slot_anchors,
                viewport_px: [win_w, win_h],
                cursor_px,
                mag_rounds,
                mag_cap,
                elapsed_s: time.elapsed_secs(),
            });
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

    #[test]
    fn customize_slot_projection_places_all_five_ak12_anchors_inside_viewport() {
        let root = crate::vehicle::catalog::default_assets_root();
        let cat = crate::infantry::catalog::ClientWeaponCatalog::load_from_assets(&root);
        let rs = cat.render_spec("ak12_2023").expect("ak12 render spec");
        let scale = weapon_1p_scale("ak12_2023", &cat);
        let pose = ViewmodelPose {
            pos_m: glam::Vec3::new(-0.04, -0.10, -0.48),
            rot_deg: glam::Vec3::new(4.0, 44.0, -7.0),
            ..Default::default()
        };
        let pts = project_weapon_customize_slots(pose, rs, scale, 1920.0, 1080.0);
        for (i, pt) in pts.iter().enumerate() {
            let [sx, sy] = pt.unwrap_or_else(|| panic!("slot {i} should project in front of camera"));
            assert!(
                sx.is_finite() && sy.is_finite() && (0.0..=1920.0).contains(&sx) && (0.0..=1080.0).contains(&sy),
                "slot {i} out of bounds: ({sx}, {sy})"
            );
        }
        // Optic sits above magazine in screen space (smaller Y is higher on screen).
        assert!(pts[0].unwrap()[1] < pts[4].unwrap()[1]);
    }

    #[test]
    fn creative_customize_options_match_sorted_catalog_and_cycle_cleanly() {
        let root = crate::vehicle::catalog::default_assets_root();
        let cat = crate::infantry::catalog::ClientWeaponCatalog::load_from_assets(&root);
        let wcat = cat.catalog.as_ref().expect("weapon catalog");

        let (opts, active_idx) =
            build_customize_slot_options(Some(wcat), "ak12_2023", 0, "", 0, &[], true);
        assert_eq!(active_idx, 0);
        assert_eq!(opts[0].target_inv_slot, -1);
        assert_eq!(opts[0].label_ru, "ШТАТНАЯ МЕХАНИКА");
        assert!(opts.len() >= 5, "ak12 picatinny_top must expose all catalog optics");

        // Verify deterministic sorted att.id order and exact `-(cat_idx + 2)` wire indices.
        for (cat_idx, opt) in opts.iter().skip(1).enumerate() {
            assert_eq!(opt.target_inv_slot, -(cat_idx as i8 + 2));
            if cat_idx > 0 {
                assert!(
                    opts[cat_idx].item_id < opt.item_id,
                    "catalog options must stay sorted by att.id"
                );
            }
        }

        // Forward (`F`) and backward (`Shift+F`) cycling wrap cleanly around all options.
        let next = next_customize_cycle_option(&opts, active_idx, 1).expect("next option");
        assert_eq!(next.target_inv_slot, -2);
        let prev = next_customize_cycle_option(&opts, active_idx, -1).expect("prev option");
        assert_eq!(prev.item_id, opts.last().unwrap().item_id);

        // Equipped optic stays at its deterministic sorted index (no jumping / oscillation!).
        let equipped_id = opts[2].item_id.clone();
        let (opts_eq, eq_idx) =
            build_customize_slot_options(Some(wcat), "ak12_2023", 0, &equipped_id, 0, &[], true);
        assert_eq!(eq_idx, 2);
        assert!(opts_eq[2].equipped);
        let after_eq = next_customize_cycle_option(&opts_eq, eq_idx, 1).expect("advance past equipped");
        assert_eq!(after_eq.item_id, opts_eq[3].item_id);
        assert_eq!(after_eq.target_inv_slot, -4);
    }

    #[test]
    fn gear_equip_action_for_held_item_maps_helmet_vest_backpack() {
        let helmet = gear_equip_action_for_held_item("helmet_6b47").expect("helmet_6b47");
        assert_eq!(helmet.0, GEAR_ACTION_EQUIP_HELMET);
        assert_eq!(helmet.1, "gear/helmet_buckle_1.ogg");

        let vest = gear_equip_action_for_held_item("vest_6b45").expect("vest_6b45");
        assert_eq!(vest.0, GEAR_ACTION_EQUIP_VEST);
        assert_eq!(vest.1, "gear/vest_velcro_1.ogg");

        let backpack = gear_equip_action_for_held_item("backpack_assault_small")
            .expect("backpack_assault_small");
        assert_eq!(backpack.0, GEAR_ACTION_EQUIP_BACKPACK);
        assert_eq!(backpack.1, "gear/backpack_zip_open_1.ogg");

        // Plates, weapons, medical items, and empty strings must NOT trigger direct wearable equip.
        assert_eq!(gear_equip_action_for_held_item("plate_ceramic_4"), None);
        assert_eq!(gear_equip_action_for_held_item("ak12_2023"), None);
        assert_eq!(gear_equip_action_for_held_item("aseptic_bandage"), None);
        assert_eq!(gear_equip_action_for_held_item(""), None);
    }
}
