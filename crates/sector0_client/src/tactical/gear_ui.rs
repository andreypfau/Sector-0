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
use mcrs_minecraft_protocol::WritePacket;
use mcrs_minecraft_protocol_game::serverbound::ServerboundSetCarriedItem;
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
use crate::infantry::state::{
    InfantryControlState, ToastIcon, ToastKind, ViewmodelPose, weapon_1p_scale,
};
use crate::protocol_bridge::{Sector0ClientWorldState, send_sector0_client_message};
use crate::render::viewmodel_pass::{latest_customize_rail_anchors, reverse_z_perspective_rh};
use crate::tactical::UiRect;
use crate::tactical::artillery::ArtilleryMapState;
use crate::tactical::radio_ew::RadioEwState;
use crate::tactical::uav::UavControlState;
use crate::vehicle::control::VehicleControlState;

pub const CUSTOMIZE_FOOTER_RU: &str =
    "[1-5] ПЛАНКА · [ПКМ] ОСМОТР · [ЛКМ] УСТАНОВИТЬ · [C/ESC] ЗАКРЫТЬ";

#[derive(Clone, Debug, Default)]
pub struct CustomizeStatBar {
    pub label: &'static str,
    pub base_01: f32,
    pub preview_01: f32,
    pub delta_good: bool,
    pub value_text: String,
}

#[derive(Clone, Debug, Default)]
pub struct CustomizeHoverStats {
    pub title: String,
    pub subtitle: String,
    pub bars: Vec<CustomizeStatBar>,
}

/// Shared Crysis/Tarkov weapon-modding layout: 5 always-visible non-overlapping rail chips
/// + compact ~295 px slide-out option tray + live stat delta inspector.
#[derive(Clone, Debug)]
pub struct CustomizeRailLayout {
    pub scale: f32,
    pub anchor_pts: [[f32; 2]; 5],
    pub raw_chip_centers: [[f32; 2]; 5],
    pub chip_rects: [UiRect; 5],
    pub tray_rect: UiRect,
    pub option_rects: Vec<UiRect>,
    pub visible_start: usize,
    pub stats_rect: UiRect,
    pub footer_rect: UiRect,
}

/// Shared DPI-scaled Backpack (`B`) layout used identically for input hit-testing and HUD rendering.
#[derive(Clone, Debug)]
pub struct BackpackLayout {
    pub scale: f32,
    pub panel: UiRect,
    pub cell_rects: Vec<UiRect>,
    /// Full 36-slot player inventory (`9..35` 9×3 main grid + `0..8` 9×1 hotbar row).
    pub inv_cell_rects: [UiRect; 36],
    pub inspector_rect: UiRect,
    pub open_gear_btn: UiRect,
    pub close_btn: UiRect,
    pub has_backpack: bool,
    pub cols: usize,
}

/// Shared DPI-scaled Plate Carrier / Gear (`G`) layout.
#[derive(Clone, Debug)]
pub struct PlateCarrierLayout {
    pub scale: f32,
    pub panel: UiRect,
    pub row_rects: [UiRect; 6],
    pub equip_btns: [UiRect; 6],
    pub unequip_btns: [UiRect; 6],
    pub open_bp_btn: UiRect,
    pub close_btn: UiRect,
}

/// Shared DPI-scaled Magazine Packing (`Shift+R`) layout.
#[derive(Clone, Debug)]
pub struct MagPackLayout {
    pub scale: f32,
    pub panel: UiRect,
    pub btn_load: UiRect,
    pub btn_unload: UiRect,
    pub btn_box: UiRect,
    pub btn_close: UiRect,
}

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
    pub chip_centers: [Option<[f32; 2]>; 5],
    pub equipped_ids: [String; 5],
    pub hovered_slot: Option<u8>,
    pub hovered_opt: Option<usize>,
    pub hover_stats: Option<CustomizeHoverStats>,
    pub panel_open_t: f32,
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

/// Short Crysis-style rail chip label (`[1] ПРИЦЕЛ`, `[2] ДУЛО`, `[3] РУКОЯТЬ`, `[4] ТАКТ.`, `[5] МАГАЗИН`).
#[must_use]
pub fn customize_rail_chip_label_ru(slot_kind: u8) -> &'static str {
    match slot_kind {
        0 => "ПРИЦЕЛ",
        1 => "ДУЛО",
        2 => "РУКОЯТЬ",
        3 => "ТАКТ.",
        4 => "МАГАЗИН",
        _ => "СЛОТ",
    }
}

/// Localized Russian display name for gear, armor, plates, backpacks, medical, ammo, and attachments.
#[must_use]
pub fn gear_display_name_ru(item_id: &str) -> String {
    if item_id.is_empty() {
        return "ПУСТО".to_owned();
    }
    if let Some(spec) = sector0_medical::armor_hook::lookup_gear_spec(item_id) {
        return spec.display_name.to_owned();
    }
    match item_id {
        "ifak_medkit" | "med_ifak" => "АПТЕЧКА ИФАК".to_owned(),
        "cms_kit" => "НАБОР ХИРУРГА КМС".to_owned(),
        "tourniquet_cat" => "ЖГУТ CAT".to_owned(),
        "aseptic_bandage" => "БИНТ АСЕПТИЧЕСКИЙ".to_owned(),
        "alu_splint" => "ШИНА АЛЮМИНИЕВАЯ".to_owned(),
        "morphine_syringe" => "ШПРИЦ МОРФИН".to_owned(),
        "adrenaline_syringe" => "ШПРИЦ АДРЕНАЛИН".to_owned(),
        "analgin_blister" => "АНАЛЬГИН".to_owned(),
        "charcoal_blister" => "УГОЛЬ АКТИВИР.".to_owned(),
        "field_plaster" => "ПЛАСТЫРЬ".to_owned(),
        "water_bottle" => "ВОДА 0.5Л".to_owned(),
        "canteen_water" => "ФЛЯГА ВОДЫ".to_owned(),
        "energy_drink" => "ЭНЕРГЕТИК".to_owned(),
        "mre_ration" => "СУХПАЁК ИРП".to_owned(),
        "ration_bar" => "БАТОНЧИК".to_owned(),
        "tushonka_can" => "ТУШЁНКА".to_owned(),
        "m67_frag_grenade" | "grenade_m67" => "ГРАНАТА M67".to_owned(),
        "f1_frag_grenade" => "ГРАНАТА Ф-1".to_owned(),
        "ammo_box_545" => "ПАЧКА 5.45×39".to_owned(),
        "ammo_box_556" => "ПАЧКА 5.56×45".to_owned(),
        "ammo_box_762x54" => "ПАЧКА 7.62×54R".to_owned(),
        "ammo_box_762x51" => "ПАЧКА 7.62×51 FMJ".to_owned(),
        "ammo_box_127x99" => "ПАЧКА 12.7×99 FMJ".to_owned(),
        "ammo_box_338" => "ПАЧКА .338 LM".to_owned(),
        "ammo_box_9x19" => "ПАЧКА 9×19".to_owned(),
        "ammo_box_50ae" => "ПАЧКА .50 AE".to_owned(),
        "ammo_box_12g" => "ПАЧКА 12/70".to_owned(),
        "tactical_radio" => "РАЦИЯ ТАКТИЧЕСКАЯ".to_owned(),
        "uav_battery" => "АКБ БПЛА".to_owned(),
        "uav_tablet" => "ПЛАНШЕТ БПЛА".to_owned(),
        "mavic_3t" => "MAVIC 3T".to_owned(),
        "fpv_quad_10" => "FPV-ДРОН 10".to_owned(),
        "rq20_puma" => "RQ-20 PUMA".to_owned(),
        "lancet_3" => "ЛАНЦЕТ-3".to_owned(),
        "shahed_136" => "ШАХЕД-136".to_owned(),
        other => attachment_name_ru(other),
    }
}

/// Armor protection class badge (`БР2..БР5`) from `lookup_gear_spec`.
#[must_use]
pub fn gear_armor_class_badge(item_id: &str) -> Option<&'static str> {
    let spec = sector0_medical::armor_hook::lookup_gear_spec(item_id)?;
    match spec.armor_class {
        2 => Some("БР2"),
        3 => Some("БР3"),
        4 => Some("БР4"),
        5 => Some("БР5"),
        _ => None,
    }
}

/// Normalizes legacy QA item aliases to canonical `item_pack::ICONS` sprite keys.
#[must_use]
pub fn icon_id_for_item(item_id: &str) -> &str {
    match item_id {
        "med_ifak" => "ifak_medkit",
        "grenade_m67" => "m67_frag_grenade",
        other => other,
    }
}

/// Top Y boundary above the bottom 9-slot `ModalHotbarDock` so `B`/`G` modals never overlap it.
#[must_use]
pub fn modal_hotbar_clearance_top_y(w: f32, h: f32) -> f32 {
    let safe_w = if w.is_finite() { w.max(200.0) } else { 1280.0 };
    let safe_h = if h.is_finite() { h.max(160.0) } else { 720.0 };
    let rects = crate::render::hud_2d::modal_hotbar_slot_rects(safe_w, safe_h, 2);
    let unit = (safe_h / 720.0).min(safe_w / 960.0).clamp(0.65, 2.5);
    let pad = (6.0 * unit).round().max(3.0);
    (rects[0].y - pad - (10.0 * unit).round()).clamp(80.0, safe_h - 16.0)
}

/// Computes the Crysis/Tarkov weapon modding layout:
/// 5 always-visible non-overlapping clickable rail chips + compact ~295 px frosted slide-out tray.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn compute_customize_rail_layout(
    w: f32,
    h: f32,
    active_slot: u8,
    options: &[CustomizeSlotOption],
    active_idx: usize,
    anchors: [Option<[f32; 2]>; 5],
    smoothed_centers: Option<[Option<[f32; 2]>; 5]>,
) -> CustomizeRailLayout {
    let safe_w = if w.is_finite() { w.max(240.0) } else { 1280.0 };
    let safe_h = if h.is_finite() { h.max(180.0) } else { 720.0 };
    let scale = (safe_h / 720.0).clamp(0.82, 1.45);
    let margin = (14.0 * scale).round();
    let foot_h = (28.0 * scale).round();
    let foot_y = safe_h - foot_h - margin * 0.7;

    let fallbacks = [
        [safe_w * 0.44, safe_h * 0.36],
        [safe_w * 0.24, safe_h * 0.46],
        [safe_w * 0.35, safe_h * 0.56],
        [safe_w * 0.31, safe_h * 0.42],
        [safe_w * 0.49, safe_h * 0.62],
    ];
    let mut anchor_pts = [[0.0_f32; 2]; 5];
    for i in 0..5 {
        anchor_pts[i] = match anchors[i] {
            Some([ax, ay])
                if ax.is_finite()
                    && ay.is_finite()
                    && ax >= -safe_w * 0.25
                    && ax <= safe_w * 1.25
                    && ay >= -safe_h * 0.25
                    && ay <= safe_h * 1.25 =>
            {
                // Clamp near-edge weapon pins cleanly instead of teleporting them onto center-screen fallbacks.
                [
                    ax.clamp(18.0, safe_w - 18.0),
                    ay.clamp(18.0, safe_h - 18.0),
                ]
            }
            _ => fallbacks[i],
        };
    }

    let act_slot = usize::from(active_slot.min(4));
    let tray_w = (295.0 * scale).round().min((safe_w - margin * 2.0).max(160.0));
    let tray_on_right = anchor_pts[act_slot][0] <= safe_w * 0.58;
    let tray_x = if tray_on_right {
        (safe_w - tray_w - margin).max(margin)
    } else {
        margin
    };

    let max_vis = 6usize;
    let count = options.len();
    let vis_count = count.min(max_vis).max(1);
    let visible_start = if count <= max_vis {
        0
    } else {
        active_idx
            .saturating_sub(max_vis / 2)
            .min(count.saturating_sub(max_vis))
    };

    let hdr_h = (34.0 * scale).round();
    let row_h = (34.0 * scale).round();
    let row_gap = (4.0 * scale).round();
    let pad = (10.0 * scale).round();
    let stats_h = (114.0 * scale).round();
    let rows_total_h = vis_count as f32 * row_h + (vis_count.saturating_sub(1)) as f32 * row_gap;
    let max_tray_h = (foot_y - margin * 2.0).max(150.0);
    let tray_h = (pad + hdr_h + rows_total_h + pad + stats_h + pad).min(max_tray_h);
    let tray_y = (anchor_pts[act_slot][1] - tray_h * 0.45)
        .clamp(margin, (foot_y - tray_h - margin * 0.5).max(margin));
    let tray_rect = UiRect::new(tray_x, tray_y, tray_w, tray_h);

    let list_y = tray_y + pad + hdr_h;
    let avail_list_h = (tray_h - pad * 3.0 - hdr_h - stats_h).max(row_h);
    let eff_row_h = if rows_total_h > avail_list_h {
        ((avail_list_h - (vis_count.saturating_sub(1)) as f32 * row_gap) / vis_count as f32)
            .clamp(22.0, row_h)
    } else {
        row_h
    };
    let mut option_rects = Vec::with_capacity(count.min(max_vis));
    for i in 0..count.min(max_vis) {
        option_rects.push(UiRect::new(
            tray_x + pad,
            list_y + i as f32 * (eff_row_h + row_gap),
            (tray_w - pad * 2.0).max(40.0),
            eff_row_h,
        ));
    }
    let stats_y = (tray_y + tray_h - pad - stats_h).max(list_y + eff_row_h + 4.0);
    let stats_rect = UiRect::new(
        tray_x + pad,
        stats_y,
        (tray_w - pad * 2.0).max(40.0),
        (tray_y + tray_h - pad - stats_y).max(40.0),
    );

    // Free viewport zone for the 5 clickable rail chips (never overlapping the option tray!).
    let (free_x0, free_x1) = if tray_on_right {
        (margin, (tray_x - 14.0 * scale).max(margin + 120.0))
    } else {
        ((tray_x + tray_w + 14.0 * scale).min(safe_w - margin - 120.0), safe_w - margin)
    };
    let free_y0 = margin + 4.0 * scale;
    let free_y1 = (foot_y - 10.0 * scale).max(free_y0 + 120.0);
    let chip_w = (134.0 * scale)
        .round()
        .min(((free_x1 - free_x0) * 0.44).max(88.0));
    let chip_h = (34.0 * scale).round();

    let mut gx = 0.0_f32;
    let mut gy = 0.0_f32;
    for [ax, ay] in &anchor_pts {
        gx += *ax;
        gy += *ay;
    }
    gx = (gx / 5.0).clamp(free_x0 + 40.0, (free_x1 - 40.0).max(free_x0 + 40.0));
    gy = (gy / 5.0).clamp(free_y0 + 40.0, (free_y1 - 40.0).max(free_y0 + 40.0));

    // Deterministic per-slot outward directions so chips fan around the 3D gun cleanly.
    let slot_bias: [[f32; 2]; 5] = [
        [0.25, -1.05],  // Optic: top
        [-1.15, -0.35], // Muzzle: far left / barrel end
        [-0.45, 1.00],  // Underbarrel: bottom-left
        [-0.95, -0.85], // Tactical side: top-left
        [0.60, 1.05],   // Mag: bottom-right
    ];
    let mut raw_centers = [[0.0_f32; 2]; 5];
    for i in 0..5 {
        let [ax, ay] = anchor_pts[i];
        let mut dx = (ax - gx) / (safe_w * 0.14).max(1.0) + slot_bias[i][0];
        let mut dy = (ay - gy) / (safe_h * 0.14).max(1.0) + slot_bias[i][1];
        let len = dx.hypot(dy);
        if len > 1e-4 {
            dx /= len;
            dy /= len;
        } else {
            dx = slot_bias[i][0];
            dy = slot_bias[i][1];
        }
        raw_centers[i] = [ax + dx * 96.0 * scale, ay + dy * 72.0 * scale];
    }

    let clamp_centers = |pts: &mut [[f32; 2]; 5]| {
        let min_x = free_x0 + chip_w * 0.5;
        let max_x = (free_x1 - chip_w * 0.5).max(min_x);
        let min_y = free_y0 + chip_h * 0.5;
        let max_y = (free_y1 - chip_h * 0.5).max(min_y);
        for p in pts.iter_mut() {
            p[0] = p[0].clamp(min_x, max_x);
            p[1] = p[1].clamp(min_y, max_y);
        }
    };
    let repel_centers = |pts: &mut [[f32; 2]; 5], iters: usize| {
        let min_dx = chip_w + 10.0 * scale;
        let min_dy = chip_h + 10.0 * scale;
        for _ in 0..iters {
            for i in 0..5 {
                for j in (i + 1)..5 {
                    let dx = pts[j][0] - pts[i][0];
                    let dy = pts[j][1] - pts[i][1];
                    let ox = min_dx - dx.abs();
                    let oy = min_dy - dy.abs();
                    if ox > 0.0 && oy > 0.0 {
                        if oy <= ox {
                            let push = (oy * 0.5 + 0.5) * if dy >= 0.0 { 1.0 } else { -1.0 };
                            pts[i][1] -= push;
                            pts[j][1] += push;
                        } else {
                            let push = (ox * 0.5 + 0.5) * if dx >= 0.0 { 1.0 } else { -1.0 };
                            pts[i][0] -= push;
                            pts[j][0] += push;
                        }
                    }
                }
            }
            clamp_centers(pts);
        }
    };

    clamp_centers(&mut raw_centers);
    repel_centers(&mut raw_centers, 18);

    let mut final_centers = raw_centers;
    if let Some(sm) = smoothed_centers {
        for i in 0..5 {
            if let Some([sx, sy]) = sm[i]
                && sx.is_finite()
                && sy.is_finite()
            {
                final_centers[i] = [sx, sy];
            }
        }
        clamp_centers(&mut final_centers);
        repel_centers(&mut final_centers, 6);
    }

    let chip_rects = std::array::from_fn(|i| {
        UiRect::new(
            (final_centers[i][0] - chip_w * 0.5).round(),
            (final_centers[i][1] - chip_h * 0.5).round(),
            chip_w,
            chip_h,
        )
    });

    let foot_w = (safe_w - margin * 2.0).min((640.0 * scale).round()).max(160.0);
    let footer_rect = UiRect::new(((safe_w - foot_w) * 0.5).round(), foot_y.round(), foot_w, foot_h);

    CustomizeRailLayout {
        scale,
        anchor_pts,
        raw_chip_centers: raw_centers,
        chip_rects,
        tray_rect,
        option_rects,
        visible_start,
        stats_rect,
        footer_rect,
    }
}

/// Computes 3–4 Tarkov-style stat delta bars (`ОТДАЧА`, `ЭРГОНОМИКА`, `ПРИЦЕЛ.`/`КРАТНОСТЬ`,
/// `СТАБИЛЬН.`/`ЁМКОСТЬ`) comparing current equipped attachments against hovering/selecting `opt`.
#[must_use]
pub fn compute_customize_hover_stats(
    catalog: Option<&sector0_weapons::WeaponCatalog>,
    weapon_id: &str,
    equipped_ids: &[String; 5],
    slot_kind: u8,
    opt: &CustomizeSlotOption,
    is_preview: bool,
) -> CustomizeHoverStats {
    let title = if opt.item_id.is_empty() {
        customize_empty_label_ru(slot_kind).to_owned()
    } else {
        opt.label_ru.clone()
    };
    let subtitle = if opt.equipped {
        "УСТАНОВЛЕНО".to_owned()
    } else if is_preview {
        "3D-ПРЕДПРОСМОТР".to_owned()
    } else {
        "ДОСТУПНО".to_owned()
    };

    let Some(cat) = catalog else {
        return CustomizeHoverStats {
            title,
            subtitle,
            bars: Vec::new(),
        };
    };
    let Some(mut base_inst) =
        sector0_weapons::WeaponInstanceState::from_catalog_default(cat, weapon_id, None)
    else {
        return CustomizeHoverStats {
            title,
            subtitle,
            bars: Vec::new(),
        };
    };
    for (i, id) in equipped_ids.iter().enumerate() {
        base_inst.attachments[i] = (!id.is_empty()).then(|| id.clone());
    }
    if slot_kind == 3 {
        base_inst.tactical_mode = sector0_weapons::TacticalMode::LaserVis;
    }
    let mut prev_inst = base_inst.clone();
    let sidx = usize::from(slot_kind.min(4));
    prev_inst.attachments[sidx] = (!opt.item_id.is_empty()).then(|| opt.item_id.clone());

    let base_stats = base_inst.effective_stats(cat);
    let prev_stats = prev_inst.effective_stats(cat);

    let mut bars = Vec::with_capacity(4);

    // 1. Recoil control (lower recoil_mult = higher bar & green delta).
    let base_rec = 0.5 * (base_stats.recoil_v_mult + base_stats.recoil_h_mult);
    let prev_rec = 0.5 * (prev_stats.recoil_v_mult + prev_stats.recoil_h_mult);
    let rec_ctrl = |m: f32| ((1.60 - m) / 1.30).clamp(0.06, 1.0);
    let rec_diff = (prev_rec - base_rec) * 100.0;
    bars.push(CustomizeStatBar {
        label: "ОТДАЧА",
        base_01: rec_ctrl(base_rec),
        preview_01: rec_ctrl(prev_rec),
        delta_good: prev_rec <= base_rec + 1e-4,
        value_text: if rec_diff.abs() >= 0.5 {
            format!("{:.0}% ({:+.0}%)", prev_rec * 100.0, rec_diff)
        } else {
            format!("{:.0}%", prev_rec * 100.0)
        },
    });

    // 2. Ergonomics (higher = better).
    let ergo_diff = prev_stats.ergo - base_stats.ergo;
    bars.push(CustomizeStatBar {
        label: "ЭРГОНОМИКА",
        base_01: (base_stats.ergo / 100.0).clamp(0.0, 1.0),
        preview_01: (prev_stats.ergo / 100.0).clamp(0.0, 1.0),
        delta_good: ergo_diff >= -0.05,
        value_text: if ergo_diff.abs() >= 0.5 {
            format!("{:.0} ({:+.0})", prev_stats.ergo, ergo_diff)
        } else {
            format!("{:.0}", prev_stats.ergo)
        },
    });

    // 3. Optic magnification OR ADS speed.
    if slot_kind == 0 {
        let base_mag = base_inst.attachments[0]
            .as_deref()
            .and_then(|id| cat.attachment(id))
            .map_or(1.0, |a| a.magnification.max(1.0));
        let prev_mag = prev_inst.attachments[0]
            .as_deref()
            .and_then(|id| cat.attachment(id))
            .map_or(1.0, |a| a.magnification.max(1.0));
        bars.push(CustomizeStatBar {
            label: "КРАТНОСТЬ",
            base_01: (base_mag / 8.0).clamp(0.125, 1.0),
            preview_01: (prev_mag / 8.0).clamp(0.125, 1.0),
            delta_good: prev_mag >= base_mag - 0.01,
            value_text: format!("{prev_mag:.1}X"),
        });
    } else {
        let ads_speed = |m: f32| (1.0 / m.max(0.45) / 1.65).clamp(0.06, 1.0);
        let ads_diff = (prev_stats.ads_time_mult - base_stats.ads_time_mult) * 100.0;
        bars.push(CustomizeStatBar {
            label: "ПРИЦЕЛ.",
            base_01: ads_speed(base_stats.ads_time_mult),
            preview_01: ads_speed(prev_stats.ads_time_mult),
            delta_good: prev_stats.ads_time_mult <= base_stats.ads_time_mult + 1e-4,
            value_text: if ads_diff.abs() >= 0.5 {
                format!("{:+.0}%", ads_diff)
            } else {
                format!("{:.0}%", prev_stats.ads_time_mult * 100.0)
            },
        });
    }

    // 4. Mag capacity OR hipfire/stability.
    if slot_kind == 4 {
        let base_cap = base_inst.attachments[4]
            .as_deref()
            .and_then(|id| cat.attachment(id))
            .map_or(0, |a| a.capacity);
        let prev_cap = prev_inst.attachments[4]
            .as_deref()
            .and_then(|id| cat.attachment(id))
            .map_or(0, |a| a.capacity);
        bars.push(CustomizeStatBar {
            label: "ЁМКОСТЬ",
            base_01: (f32::from(base_cap) / 60.0).clamp(0.0, 1.0),
            preview_01: (f32::from(prev_cap) / 60.0).clamp(0.0, 1.0),
            delta_good: prev_cap >= base_cap,
            value_text: format!("{prev_cap} ПАТР."),
        });
    } else if slot_kind == 3 {
        let hip_ctrl = |m: f32| ((1.50 - m) / 1.20).clamp(0.06, 1.0);
        let hip_diff = (prev_stats.hipfire_spread_mult - base_stats.hipfire_spread_mult) * 100.0;
        bars.push(CustomizeStatBar {
            label: "ОТ БЕДРА",
            base_01: hip_ctrl(base_stats.hipfire_spread_mult),
            preview_01: hip_ctrl(prev_stats.hipfire_spread_mult),
            delta_good: prev_stats.hipfire_spread_mult <= base_stats.hipfire_spread_mult + 1e-4,
            value_text: if hip_diff.abs() >= 0.5 {
                format!("{:+.0}%", hip_diff)
            } else {
                format!("{:.0}%", prev_stats.hipfire_spread_mult * 100.0)
            },
        });
    } else {
        let stab = |m: f32| ((1.60 - m) / 1.30).clamp(0.06, 1.0);
        let sway_diff = (prev_stats.sway_mult - base_stats.sway_mult) * 100.0;
        bars.push(CustomizeStatBar {
            label: "СТАБИЛЬН.",
            base_01: stab(base_stats.sway_mult),
            preview_01: stab(prev_stats.sway_mult),
            delta_good: prev_stats.sway_mult <= base_stats.sway_mult + 1e-4,
            value_text: if sway_diff.abs() >= 0.5 {
                format!("{:+.0}%", sway_diff)
            } else {
                format!("{:.0}%", prev_stats.sway_mult * 100.0)
            },
        });
    }

    CustomizeHoverStats {
        title,
        subtitle,
        bars,
    }
}

/// Computes the responsive DPI layout for the Backpack (`B`) panel strictly above the 9-slot hotbar dock,
/// placing the backpack grid on the left and all 36 player inventory slots (`9..35` + `0..8`) on the right.
#[must_use]
pub fn compute_backpack_layout(w: f32, h: f32, capacity: usize, has_backpack: bool) -> BackpackLayout {
    let safe_w = if w.is_finite() { w.max(240.0) } else { 1280.0 };
    let safe_h = if h.is_finite() { h.max(180.0) } else { 720.0 };
    let scale = (safe_h / 720.0).clamp(0.75, 1.45);
    let top_limit = modal_hotbar_clearance_top_y(safe_w, safe_h);

    if !has_backpack {
        let pad = (14.0 * scale).round();
        let pw = (390.0 * scale).round().min((safe_w - 20.0).max(200.0));
        let ph = (138.0 * scale).round().min((top_limit - 20.0).max(100.0));
        let ox = ((safe_w - pw) * 0.5).round();
        let oy = ((top_limit - ph) * 0.45)
            .clamp(12.0, (top_limit - ph - 8.0).max(12.0))
            .round();
        let close_sz = (22.0 * scale).round();
        let close_btn = UiRect::new(
            ox + pw - pad - close_sz,
            oy + (10.0 * scale).round(),
            close_sz,
            close_sz,
        );
        let btn_w = (230.0 * scale).round().min(pw - pad * 2.0);
        let btn_h = (32.0 * scale).round();
        let open_gear_btn = UiRect::new(
            (ox + (pw - btn_w) * 0.5).round(),
            (oy + ph - pad - btn_h).round(),
            btn_w,
            btn_h,
        );
        return BackpackLayout {
            scale,
            panel: UiRect::new(ox, oy, pw, ph),
            cell_rects: Vec::new(),
            inv_cell_rects: [UiRect::default(); 36],
            inspector_rect: UiRect::default(),
            open_gear_btn,
            close_btn,
            has_backpack: false,
            cols: 6,
        };
    }

    let cap = capacity.clamp(6, 30);
    let cols = 6usize;
    let inv_cols = 9usize;
    let total_cols = cols + inv_cols;
    let rows = cap.div_ceil(cols);
    let max_pw = (safe_w - 16.0).max(200.0);
    let max_ph = (top_limit - 12.0).max(110.0);
    let compact = (max_ph / 380.0).min(max_pw / 760.0).clamp(0.42, 1.0);
    let pad = (14.0 * scale * compact).round().max(5.0);
    let gap = (5.0 * scale * compact).round().max(2.0);
    let div_gap = (16.0 * scale * compact).round().max(6.0);
    let hotbar_gap = (10.0 * scale * compact).round().max(4.0);
    let hdr_h = (54.0 * scale * compact).round().max(24.0);
    let inv_lbl_h = (16.0 * scale * compact).round().max(8.0);
    let insp_h = (48.0 * scale * compact).round().max(22.0);

    let avail_w = (max_pw - pad * 2.0 - div_gap - gap * (total_cols - 2) as f32).max(120.0);
    let avail_h = (max_ph - pad * 2.0 - hdr_h - insp_h - gap).max(60.0);
    let bp_h_cell = (avail_h - gap * rows.saturating_sub(1) as f32) / rows as f32;
    let inv_h_cell = (avail_h - inv_lbl_h - hotbar_gap - gap * 2.0) / 4.0;
    let cell = (52.0 * scale)
        .min(avail_w / total_cols as f32)
        .min(bp_h_cell)
        .min(inv_h_cell)
        .floor()
        .max(10.0);

    let bp_grid_w = cols as f32 * cell + (cols - 1) as f32 * gap;
    let inv_grid_w = inv_cols as f32 * cell + (inv_cols - 1) as f32 * gap;
    let bp_grid_h = rows as f32 * cell + rows.saturating_sub(1) as f32 * gap;
    let inv_grid_h = inv_lbl_h + 4.0 * cell + 2.0 * gap + hotbar_gap;
    let grid_h = bp_grid_h.max(inv_grid_h);

    let pw = (pad * 2.0 + bp_grid_w + div_gap + inv_grid_w).min(max_pw);
    let ph = (pad + hdr_h + grid_h + gap + insp_h + pad).min(max_ph);
    let ox = ((safe_w - pw) * 0.5)
        .clamp(4.0, (safe_w - pw - 4.0).max(4.0))
        .round();
    let oy = ((top_limit - ph) * 0.5)
        .clamp(6.0, (top_limit - ph - 4.0).max(6.0))
        .round();

    let close_sz = (22.0 * scale * compact).round().max(14.0);
    let hdr_btn_y = oy + (8.0 * scale * compact).round().max(4.0);
    let close_btn = UiRect::new(ox + pw - pad - close_sz, hdr_btn_y, close_sz, close_sz);
    let gear_btn_w = (128.0 * scale * compact).round().min((pw * 0.34).max(58.0));
    let open_gear_btn = UiRect::new(
        close_btn.x - gear_btn_w - (6.0 * scale * compact).round().max(3.0),
        hdr_btn_y,
        gear_btn_w,
        close_sz,
    );

    let bp_x0 = (ox + pad).round();
    let grid_y0 = (oy + pad + hdr_h).round();
    let mut cell_rects = Vec::with_capacity(cap);
    for slot in 0..cap {
        let r = slot / cols;
        let c = slot % cols;
        cell_rects.push(UiRect::new(
            bp_x0 + c as f32 * (cell + gap),
            grid_y0 + r as f32 * (cell + gap),
            cell,
            cell,
        ));
    }

    let inv_x0 = (bp_x0 + bp_grid_w + div_gap).round();
    let inv_y0 = (grid_y0 + inv_lbl_h).round();
    let mut inv_cell_rects = [UiRect::default(); 36];
    for slot in 9..36usize {
        let rel = slot - 9;
        let r = rel / inv_cols;
        let c = rel % inv_cols;
        inv_cell_rects[slot] = UiRect::new(
            inv_x0 + c as f32 * (cell + gap),
            inv_y0 + r as f32 * (cell + gap),
            cell,
            cell,
        );
    }
    let hotbar_y = inv_y0 + 3.0 * cell + 2.0 * gap + hotbar_gap;
    for slot in 0..9usize {
        inv_cell_rects[slot] = UiRect::new(
            inv_x0 + slot as f32 * (cell + gap),
            hotbar_y,
            cell,
            cell,
        );
    }

    let insp_y = (grid_y0 + grid_h + gap).min(oy + ph - pad - insp_h);
    let inspector_rect = UiRect::new(
        ox + pad,
        insp_y,
        (pw - pad * 2.0).max(80.0),
        (oy + ph - pad - insp_y).max(18.0),
    );

    BackpackLayout {
        scale,
        panel: UiRect::new(ox, oy, pw, ph),
        cell_rects,
        inv_cell_rects,
        inspector_rect,
        open_gear_btn,
        close_btn,
        has_backpack: true,
        cols,
    }
}

/// Computes the responsive DPI layout for the Plate Carrier / Gear (`G`) panel strictly above the hotbar dock.
#[must_use]
pub fn compute_plate_carrier_layout(w: f32, h: f32) -> PlateCarrierLayout {
    let safe_w = if w.is_finite() { w.max(240.0) } else { 1280.0 };
    let safe_h = if h.is_finite() { h.max(180.0) } else { 720.0 };
    let scale = (safe_h / 720.0).clamp(0.78, 1.45);
    let top_limit = modal_hotbar_clearance_top_y(safe_w, safe_h);
    let pad = (12.0 * scale).round();
    let margin = (18.0 * scale).round();

    let pw = (392.0 * scale).round().min((safe_w - 20.0).max(210.0));
    let hdr_h = (34.0 * scale).round();
    let foot_h = (60.0 * scale).round();
    let gap = (6.0 * scale).round();
    let max_ph = (top_limit - 16.0).max(120.0);
    let avail_rows_h = (max_ph - pad * 2.0 - hdr_h - foot_h - gap * 5.0).max(84.0);
    let row_h = (52.0 * scale).min(avail_rows_h / 6.0).floor().max(18.0);
    let ph = (pad * 2.0 + hdr_h + 6.0 * row_h + 5.0 * gap + foot_h).min(max_ph);

    let ox = if safe_w >= pw + margin * 2.0 + 160.0 {
        (safe_w - pw - margin).round()
    } else {
        ((safe_w - pw) * 0.5).round()
    };
    let oy = ((top_limit - ph) * 0.5)
        .clamp(10.0, (top_limit - ph - 6.0).max(10.0))
        .round();

    let close_sz = (22.0 * scale).round();
    let close_btn = UiRect::new(ox + pw - pad - close_sz, oy + (8.0 * scale).round(), close_sz, close_sz);

    let btn_w = (58.0 * scale).round().min(pw * 0.20);
    let btn_h = (22.0 * scale).round().min((row_h - 8.0).max(16.0));
    let btn_gap = (4.0 * scale).round();

    let mut row_rects = [UiRect::default(); 6];
    let mut equip_btns = [UiRect::default(); 6];
    let mut unequip_btns = [UiRect::default(); 6];
    for idx in 0..6 {
        let ry = oy + pad + hdr_h + idx as f32 * (row_h + gap);
        let rx = ox + pad;
        let rw = (pw - pad * 2.0).max(80.0);
        row_rects[idx] = UiRect::new(rx, ry, rw, row_h);
        let by = ry + ((row_h - btn_h) * 0.5).round();
        let un_x = rx + rw - btn_w - (6.0 * scale).round();
        let eq_x = un_x - btn_w - btn_gap;
        equip_btns[idx] = UiRect::new(eq_x, by, btn_w, btn_h);
        unequip_btns[idx] = UiRect::new(un_x, by, btn_w, btn_h);
    }

    let bp_btn_h = (28.0 * scale).round();
    let open_bp_btn = UiRect::new(
        ox + pad,
        (oy + ph - pad - bp_btn_h).round(),
        (pw - pad * 2.0).max(80.0),
        bp_btn_h,
    );

    PlateCarrierLayout {
        scale,
        panel: UiRect::new(ox, oy, pw, ph),
        row_rects,
        equip_btns,
        unequip_btns,
        open_bp_btn,
        close_btn,
    }
}

/// Computes the responsive DPI layout for the Magazine Packing (`Shift+R`) panel.
#[must_use]
pub fn compute_mag_pack_layout(w: f32, h: f32) -> MagPackLayout {
    let safe_w = if w.is_finite() { w.max(240.0) } else { 1280.0 };
    let safe_h = if h.is_finite() { h.max(180.0) } else { 720.0 };
    let scale = (safe_h / 720.0).clamp(0.82, 1.45);
    let pad = (14.0 * scale).round();
    let pw = (430.0 * scale).round().min((safe_w - 20.0).max(220.0));
    let ph = (206.0 * scale).round().min((safe_h - 32.0).max(150.0));
    let ox = ((safe_w - pw) * 0.5).round();
    let oy = (safe_h - ph - (44.0 * scale).round()).clamp(12.0, (safe_h - ph - 12.0).max(12.0)).round();

    let close_sz = (22.0 * scale).round();
    let btn_close = UiRect::new(ox + pw - pad - close_sz, oy + (10.0 * scale).round(), close_sz, close_sz);

    let btn_h = (30.0 * scale).round();
    let btn_y = (oy + ph - pad - btn_h).round();
    let gap = (6.0 * scale).round();
    let inner_w = (pw - pad * 2.0).max(120.0);
    let bw = ((inner_w - gap * 2.0) / 3.0).floor().max(36.0);
    let btn_load = UiRect::new(ox + pad, btn_y, bw, btn_h);
    let btn_unload = UiRect::new(ox + pad + bw + gap, btn_y, bw, btn_h);
    let btn_box = UiRect::new(ox + pad + (bw + gap) * 2.0, btn_y, (inner_w - (bw + gap) * 2.0).max(36.0), btn_h);

    MagPackLayout {
        scale,
        panel: UiRect::new(ox, oy, pw, ph),
        btn_load,
        btn_unload,
        btn_box,
        btn_close,
    }
}

const HELMET_BUCKLE_CLIPS: [&str; 3] = [
    "gear/helmet_buckle_1.ogg",
    "gear/helmet_buckle_2.ogg",
    "gear/helmet_buckle_3.ogg",
];
const VEST_VELCRO_CLIPS: [&str; 3] = [
    "gear/vest_velcro_1.ogg",
    "gear/vest_velcro_2.ogg",
    "gear/vest_velcro_3.ogg",
];
const PLATE_CERAMIC_CLIPS: [&str; 3] = [
    "gear/plate_slide_ceramic_1.ogg",
    "gear/plate_slide_ceramic_2.ogg",
    "gear/plate_slide_ceramic_3.ogg",
];
const PLATE_STEEL_CLIPS: [&str; 3] = [
    "gear/plate_slide_steel_1.ogg",
    "gear/plate_slide_steel_2.ogg",
    "gear/plate_slide_steel_3.ogg",
];
const PLATE_UHMWPE_CLIPS: [&str; 3] = [
    "gear/plate_slide_uhmwpe_1.ogg",
    "gear/plate_slide_uhmwpe_2.ogg",
    "gear/plate_slide_uhmwpe_3.ogg",
];
const BACKPACK_ZIP_OPEN_CLIPS: [&str; 3] = [
    "gear/backpack_zip_open_1.ogg",
    "gear/backpack_zip_open_2.ogg",
    "gear/backpack_zip_open_3.ogg",
];
const BACKPACK_ZIP_CLOSE_CLIPS: [&str; 3] = [
    "gear/backpack_zip_close_1.ogg",
    "gear/backpack_zip_close_2.ogg",
    "gear/backpack_zip_close_3.ogg",
];
const RATTLE_HEAVY_CLIPS: [&str; 3] = [
    "gear/rattle_heavy_1.ogg",
    "gear/rattle_heavy_2.ogg",
    "gear/rattle_heavy_3.ogg",
];

#[must_use]
pub(crate) fn plate_slide_sound_for_item(item_id: &str, variant: u32) -> &'static str {
    let idx = (variant % 3) as usize;
    match sector0_medical::armor_hook::lookup_gear_spec(item_id).map(|s| s.material) {
        Some(sector0_medical::armor_hook::ArmorMaterial::Steel) => PLATE_STEEL_CLIPS[idx],
        Some(sector0_medical::armor_hook::ArmorMaterial::Uhmwpe) => PLATE_UHMWPE_CLIPS[idx],
        _ => PLATE_CERAMIC_CLIPS[idx],
    }
}

#[must_use]
pub(crate) fn backpack_zip_sound(open: bool, variant: u32) -> &'static str {
    let idx = (variant % 3) as usize;
    if open {
        BACKPACK_ZIP_OPEN_CLIPS[idx]
    } else {
        BACKPACK_ZIP_CLOSE_CLIPS[idx]
    }
}

#[must_use]
pub(crate) fn vest_velcro_sound(variant: u32) -> &'static str {
    VEST_VELCRO_CLIPS[(variant % 3) as usize]
}

#[must_use]
pub(crate) fn gear_rattle_sound(variant: u32) -> &'static str {
    RATTLE_HEAVY_CLIPS[(variant % 3) as usize]
}

/// Slot- and material-appropriate tactile foley sound for equipping/unequipping wearable gear rows (`0..6`).
#[must_use]
pub(crate) fn gear_row_sound_for_item(
    row: usize,
    equip: bool,
    item_id: &str,
    variant: u32,
) -> &'static str {
    let idx = (variant % 3) as usize;
    match row {
        0 => HELMET_BUCKLE_CLIPS[idx],
        1 => VEST_VELCRO_CLIPS[idx],
        2 | 3 => plate_slide_sound_for_item(item_id, variant),
        4 => backpack_zip_sound(equip, variant),
        _ => "radio/toggle_clunk.ogg",
    }
}

fn backpack_transfer_sound(item_id: &str, to_backpack: bool, variant: u32) -> &'static str {
    if sector0_medical::armor_hook::lookup_gear_spec(item_id).is_some()
        || item_id.starts_with("ammo_")
        || item_id.starts_with("mag_")
    {
        gear_rattle_sound(variant)
    } else {
        backpack_zip_sound(to_backpack, variant)
    }
}

/// Reads wearable armor/plate durability (`s0_gear_dur`) from item `CustomData`, falling back to `default_max`.
#[must_use]
pub(crate) fn read_gear_durability_from_custom_data(
    cd: &mcrs_minecraft_item_component::CustomData,
    default_max: f32,
) -> f32 {
    let raw = match cd.0.get("s0_gear_dur") {
        Some(NbtTag::Float(v)) => *v,
        Some(NbtTag::Double(v)) => *v as f32,
        Some(NbtTag::Int(v)) => *v as f32,
        Some(NbtTag::Short(v)) => f32::from(*v),
        Some(NbtTag::Byte(v)) => f32::from(*v),
        _ => default_max,
    };
    if raw.is_finite() {
        raw.clamp(0.0, default_max.max(0.0))
    } else {
        default_max.max(0.0)
    }
}

/// Picks the highest-durability compatible gear slot across inventory candidates (`0..36`).
#[must_use]
pub(crate) fn pick_best_gear_slot(
    candidates: &[(u8, &str, f32)],
    expected_kind: sector0_medical::armor_hook::GearItemKind,
    preferred_slot: Option<u8>,
) -> Option<(u8, String)> {
    candidates
        .iter()
        .filter(|(_, item_id, _)| {
            sector0_medical::armor_hook::lookup_gear_spec(item_id)
                .is_some_and(|spec| spec.kind == expected_kind)
        })
        .max_by(|(slot_a, _, dur_a), (slot_b, _, dur_b)| {
            let da = if dur_a.is_finite() { *dur_a } else { 0.0 };
            let db = if dur_b.is_finite() { *dur_b } else { 0.0 };
            da.total_cmp(&db)
                .then_with(|| (preferred_slot == Some(*slot_a)).cmp(&(preferred_slot == Some(*slot_b))))
                .then_with(|| slot_b.cmp(slot_a))
        })
        .map(|(slot, id, _)| (*slot, (*id).to_owned()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackpackDepositCheck {
    Allow,
    EmptySlot,
    NonSector0Item,
    NestedBackpack,
    BackpackFull,
}

/// Validates depositing an inventory slot into a backpack (rejects vanilla non-Sector0 items and nested backpacks).
#[must_use]
pub fn validate_backpack_deposit(
    has_item: bool,
    item_id: Option<&str>,
    bp_has_free_slot: bool,
) -> BackpackDepositCheck {
    if !has_item {
        return BackpackDepositCheck::EmptySlot;
    }
    let Some(id) = item_id.filter(|s| !s.is_empty()) else {
        return BackpackDepositCheck::NonSector0Item;
    };
    if sector0_medical::armor_hook::lookup_gear_spec(id)
        .is_some_and(|spec| spec.kind == sector0_medical::armor_hook::GearItemKind::Backpack)
    {
        return BackpackDepositCheck::NestedBackpack;
    }
    if !bp_has_free_slot {
        return BackpackDepositCheck::BackpackFull;
    }
    BackpackDepositCheck::Allow
}

/// Returns the first empty slot index in `0..36` for 1-click backpack-to-inventory transfers.
#[must_use]
pub fn find_first_empty_inv_slot(occupied: &[bool; 36]) -> Option<u8> {
    occupied.iter().position(|&occ| !occ).map(|idx| idx as u8)
}

/// Returns the first free slot index in `0..capacity` inside a backpack.
#[must_use]
pub fn find_first_empty_backpack_slot(bp: &BackpackContentsSyncMsg) -> Option<u8> {
    let cap = usize::from(bp.capacity.clamp(6, 30));
    (0..cap)
        .find(|&slot| !bp.slots.iter().any(|e| usize::from(e.slot_index) == slot))
        .map(|slot| slot as u8)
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
        "optic_aimpoint_t2" => "AIMPOINT T-2 1X".to_owned(),
        "optic_okp7" => "ОКП-7 1X".to_owned(),
        "optic_vortex_razor_6x" => "VORTEX RAZOR 6X".to_owned(),
        "optic_rmr_pistol" => "TRIJICON RMR 1X".to_owned(),
        "muzzle_ak12_brake" => "ДТК АК-12".to_owned(),
        "muzzle_ak12_suppressor" => "ГЛУШИТЕЛЬ ТГП-А".to_owned(),
        "muzzle_m4_sf3p" => "SUREFIRE SF3P".to_owned(),
        "muzzle_socom556_rc2" => "SOCOM556-RC2".to_owned(),
        "muzzle_awm_brake" => "ДТК AWM .338".to_owned(),
        "muzzle_awm_suppressor" => "ГЛУШИТЕЛЬ AWM .338".to_owned(),
        "muzzle_svds_flash" => "ПЛАМЕГАСИТЕЛЬ СВДС".to_owned(),
        "muzzle_pistol_9mm_supp" => "ГЛУШИТЕЛЬ 9X19".to_owned(),
        "muzzle_salvo12_supp" => "ГЛУШИТЕЛЬ SALVO 12".to_owned(),
        "muzzle_gk02_brake" => "ДТК ИЛЬИНА ГК-02".to_owned(),
        "muzzle_762_pbs_supp" => "ГЛУШИТЕЛЬ ТГП-В 7.62".to_owned(),
        "muzzle_lmg_heavy_comp" => "ТЯЖЁЛЫЙ ДТК 7.62".to_owned(),
        "grip_rk1_vert" => "ЗЕНИТКА РК-1".to_owned(),
        "grip_afg2_angled" => "MAGPUL AFG-2".to_owned(),
        "grip_se5_express" => "STARK SE-5 EXPRESS".to_owned(),
        "grip_b25u_canted" => "РК-1 НА Б-25У (45°)".to_owned(),
        "tac_perst4" => "ЛЦУ ПЕРСТ-4".to_owned(),
        "tac_peq15" => "AN/PEQ-15".to_owned(),
        "tac_klesh2ps" => "ФОНАРЬ КЛЕЩ-2ПС".to_owned(),
        "tac_x400_ultra" => "SUREFIRE X400 ULTRA".to_owned(),
        "tac_dbal_pl" => "STEINER DBAL-PL".to_owned(),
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
        "mag_pkm_100" => "КОРОБ ПКМ (100)".to_owned(),
        "mag_m249_100" => "КОРОБ M249 (100)".to_owned(),
        "mag_m240b_100" => "КОРОБ M240B (100)".to_owned(),
        "mag_rpk74_45" => "МАГАЗИН РПК-74 (45)".to_owned(),
        "mag_sv98_10" => "МАГАЗИН СВ-98 (10)".to_owned(),
        "mag_m24_5" => "ВНУТРЕННИЙ МАГАЗИН M24 (5)".to_owned(),
        "mag_m82_10" => "МАГАЗИН BARRETT M82 (10)".to_owned(),
        "s0_pkm" => "ПКМ".to_owned(),
        "s0_m249" => "M249".to_owned(),
        "s0_m240b" => "M240B".to_owned(),
        "s0_rpk74" => "РПК-74".to_owned(),
        "s0_sv98" => "СВ-98".to_owned(),
        "s0_m24" => "M24".to_owned(),
        "s0_m82" => "BARRETT M82".to_owned(),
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
    pub cursor_px: Option<Vec2>,
    pub panel_open_t: f32,
    pub transfer_flash_01: f32,
    pub transfer_flash_slot: Option<usize>,
    pub customize_hovered_slot: Option<u8>,
    pub customize_hovered_opt: Option<usize>,
    pub customize_hover_stats: Option<CustomizeHoverStats>,
    customize_chip_centers: [Option<[f32; 2]>; 5],
    last_panel_kind: GearPanelKind,
    last_hovered_opt: Option<(u8, usize)>,
    last_server_mag_pack_active: bool,
    pub(crate) pending_open_backpack: bool,
    pub(crate) sound_seq: u32,
    pub qa: QaGearPreview,
}

#[derive(SystemParam)]
pub struct GearUiGuard<'w> {
    assets: Option<Res<'w, crate::render::geo_gbuffer::Sector0AssetsRoot>>,
    gui_size: Option<Res<'w, mcrs_minecraft_gui_scene::GuiSize>>,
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
        shift: bool,
        variant: u32,
    ) -> Option<(u8, &'static str, &'static str)> {
        let (slots, _, _) = self.player.iter().next()?;
        let entity = slots.get(usize::from(held_slot))?;
        let (cd, _) = self.items.get(entity).ok()?;
        let item_id = cd.0.get_string("sector0_item_id")?;
        gear_equip_action_for_held_item_ex(item_id, shift, variant)
    }

    pub(crate) fn find_best_gear_slot(
        &self,
        expected_kind: sector0_medical::armor_hook::GearItemKind,
        preferred_slot: Option<u8>,
    ) -> Option<(u8, String)> {
        let (slots, _, _) = self.player.iter().next()?;
        let mut candidates: Vec<(u8, &str, f32)> = Vec::new();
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
            let Some(spec) = sector0_medical::armor_hook::lookup_gear_spec(item_id) else {
                continue;
            };
            let dur = read_gear_durability_from_custom_data(cd, spec.max_durability);
            candidates.push((idx as u8, item_id, dur));
        }
        pick_best_gear_slot(&candidates, expected_kind, preferred_slot)
    }

    pub(crate) fn slot_occupancy_and_item(&self, slot: usize) -> (bool, Option<String>) {
        let Some((slots, _, _)) = self.player.iter().next() else {
            return (false, None);
        };
        let Some(ent) = slots.get(slot) else {
            return (false, None);
        };
        let item_id = self
            .items
            .get(ent)
            .ok()
            .and_then(|(cd, _)| cd.0.get_string("sector0_item_id"))
            .map(str::to_owned);
        (true, item_id)
    }

    pub(crate) fn first_empty_inv_slot(&self) -> Option<u8> {
        let (slots, _, _) = self.player.iter().next()?;
        let occupied = std::array::from_fn::<bool, 36, _>(|idx| slots.get(idx).is_some());
        find_first_empty_inv_slot(&occupied)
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

    pub(crate) fn next_sound_seq(&mut self) -> u32 {
        let seq = self.sound_seq;
        self.sound_seq = self.sound_seq.wrapping_add(1);
        seq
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
            capacity: 30,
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
/// on-foot RMB equipping of helmets, vests, backpacks, and armor plates (`RMB` front / `Shift+RMB` back).
#[must_use]
pub fn gear_equip_action_for_held_item_ex(
    item_id: &str,
    shift: bool,
    variant: u32,
) -> Option<(u8, &'static str, &'static str)> {
    let spec = sector0_medical::armor_hook::lookup_gear_spec(item_id)?;
    let idx = (variant % 3) as usize;
    match spec.kind {
        sector0_medical::armor_hook::GearItemKind::Helmet => Some((
            GEAR_ACTION_EQUIP_HELMET,
            HELMET_BUCKLE_CLIPS[idx],
            "НАДЕВАНИЕ ШЛЕМА...",
        )),
        sector0_medical::armor_hook::GearItemKind::Vest => Some((
            GEAR_ACTION_EQUIP_VEST,
            VEST_VELCRO_CLIPS[idx],
            "НАДЕВАНИЕ БРОНЕЖИЛЕТА...",
        )),
        sector0_medical::armor_hook::GearItemKind::Backpack => Some((
            GEAR_ACTION_EQUIP_BACKPACK,
            BACKPACK_ZIP_OPEN_CLIPS[idx],
            "НАДЕВАНИЕ РЮКЗАКА...",
        )),
        sector0_medical::armor_hook::GearItemKind::Plate => Some((
            if shift {
                GEAR_ACTION_SWAP_BACK_PLATE
            } else {
                GEAR_ACTION_SWAP_FRONT_PLATE
            },
            plate_slide_sound_for_item(item_id, variant),
            if shift {
                "УСТАНОВКА ЗАДНЕЙ ПЛИТЫ..."
            } else {
                "УСТАНОВКА ПЕРЕДНЕЙ ПЛИТЫ..."
            },
        )),
    }
}

/// Maps a held `sector0_item_id` to `(gear_action_kind, sound_path, toast_ru)` for default (non-shift) RMB equip.
#[must_use]
pub fn gear_equip_action_for_held_item(
    item_id: &str,
) -> Option<(u8, &'static str, &'static str)> {
    gear_equip_action_for_held_item_ex(item_id, false, 0)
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
    mut selected_q: Query<&mut Selected, With<Player>>,
    mut connections: Query<&mut ClientConnection>,
    mut gear_ui: ResMut<GearUiState>,
    mut sound_requests: MessageWriter<PlaySoundRequest>,
    mut cues: MessageWriter<crate::audio::InterfaceCue>,
) {
    let dt = time.delta_secs().clamp(0.0, 0.25);
    if gear_ui.transfer_flash_01 > 0.0 {
        gear_ui.transfer_flash_01 = (gear_ui.transfer_flash_01 - dt * 2.8).max(0.0);
        if gear_ui.transfer_flash_01 <= 0.001 {
            gear_ui.transfer_flash_slot = None;
        }
    }
    if joined.is_empty() {
        gear_ui.pending = None;
        gear_ui.prepared = Load::default();
        gear_ui.prepared_id = None;
        gear_ui.subscribe_after = 0.;
        gear_ui.bench = None;
        gear_ui.active_panel = GearPanelKind::None;
        gear_ui.last_panel_kind = GearPanelKind::None;
        gear_ui.panel_open_t = 0.0;
        gear_ui.cursor_px = None;
        gear_ui.customize_hovered_slot = None;
        gear_ui.customize_hovered_opt = None;
        gear_ui.customize_hover_stats = None;
        gear_ui.customize_chip_centers = [None; 5];
        gear_ui.last_hovered_opt = None;
        gear_ui.last_server_mag_pack_active = false;
        gear_ui.pending_open_backpack = false;
        guard.inf.customize_open = false;
        guard.inf.customize_preview = None;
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
        || guard.arty.open
        || guard.radio.radio_panel_open
        || guard.radio.ew_panel_open
        || guard.inf.med_inspect_open
    {
        // Auto-close B/G/C/MagPack modals whenever an `E` inventory/container/creative screen opens
        // so Sector-0 panels never linger behind vanilla screens.
        if screen_open && gear_ui.active_panel != GearPanelKind::None {
            let prev = gear_ui.active_panel;
            if let Some(mut conn) = connections.iter_mut().next() {
                send_panel_close_packet(prev, &mut conn);
            }
            gear_ui.active_panel = GearPanelKind::None;
            gear_ui.last_panel_kind = GearPanelKind::None;
            gear_ui.panel_open_t = 0.0;
        }
        if !screen_open {
            gear_ui.pending_open_backpack = false;
        }
        gear_ui.bench = None;
        gear_ui.cursor_px = None;
        gear_ui.customize_hovered_slot = None;
        gear_ui.customize_hovered_opt = None;
        gear_ui.customize_hover_stats = None;
        gear_ui.last_hovered_opt = None;
        guard.inf.customize_open = false;
        guard.inf.customize_preview = None;
        clear_customize_hud_snapshot();
        return;
    }
    if std::mem::take(&mut gear_ui.pending_open_backpack) {
        gear_ui.active_panel = GearPanelKind::Backpack;
        gear_ui.panel_open_t = 0.05;
    }
    if gear_ui.active_panel != gear_ui.last_panel_kind {
        gear_ui.last_panel_kind = gear_ui.active_panel;
        gear_ui.panel_open_t = if gear_ui.active_panel == GearPanelKind::None {
            0.0
        } else {
            0.05
        };
        gear_ui.customize_hovered_slot = None;
        gear_ui.customize_hovered_opt = None;
        gear_ui.customize_hover_stats = None;
        gear_ui.customize_chip_centers = [None; 5];
        gear_ui.last_hovered_opt = None;
        if gear_ui.active_panel != GearPanelKind::WeaponCustomize {
            guard.inf.customize_preview = None;
        }
    }
    if gear_ui.active_panel != GearPanelKind::None {
        gear_ui.panel_open_t = (gear_ui.panel_open_t + dt / 0.13).clamp(0.0, 1.0);
    } else {
        gear_ui.panel_open_t = 0.0;
        gear_ui.cursor_px = None;
    }
    guard.inf.customize_open = gear_ui.active_panel == GearPanelKind::WeaponCustomize;
    if gear_ui.active_panel == GearPanelKind::WeaponCustomize {
        guard.inf.customize_slot = gear_ui.customize_slot;
    } else {
        guard.inf.customize_preview = None;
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

    let mut held_slot = selected_q.iter().next().map(|s| s.0.min(8)).unwrap_or(0);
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
        let seq = gear_ui.next_sound_seq();
        sound_requests.write(PlaySoundRequest {
            relative_path: vest_velcro_sound(seq).to_owned(),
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
        let seq = gear_ui.next_sound_seq();
        sound_requests.write(PlaySoundRequest {
            relative_path: backpack_zip_sound(opening, seq).to_owned(),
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
            gear_ui.customize_chip_centers = [None; 5];
            gear_ui.panel_open_t = 0.05;
        } else {
            guard.inf.customize_preview = None;
            gear_ui.customize_hovered_slot = None;
            gear_ui.customize_hovered_opt = None;
            gear_ui.customize_hover_stats = None;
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
        let local_gear = active_local_gear(&world_state, &gear_ui, local_id);
        let gear_busy = local_gear.is_some_and(|g| g.active_action_kind != GEAR_ACTION_NONE);
        let has_vest = local_gear.is_some_and(|g| !g.vest_id.is_empty());
        if cursor_grabbed
            && !has_active_weapon
            && !gear_busy
            && guard.inf.using.is_none()
            && guard.inf.parkour.is_none()
            && guard.inf.roll.is_none()
            && buttons.just_pressed(MouseButton::Right)
            && let Some((action_kind, sound_path, toast_ru)) =
                bag.held_gear_equip_action(held_slot, shift, gear_ui.sound_seq)
            && let Some(mut conn) = connections.iter_mut().next()
        {
            let is_plate = matches!(
                action_kind,
                GEAR_ACTION_SWAP_FRONT_PLATE | GEAR_ACTION_SWAP_BACK_PLATE
            );
            if is_plate && !has_vest {
                guard.inf.push_toast(
                    "СНАЧАЛА НАДЕНЬТЕ БРОНЕЖИЛЕТ",
                    [0.98, 0.72, 0.28, 1.0],
                    ToastKind::Warning,
                    ToastIcon::Warning,
                );
            } else {
                let _ = gear_ui.next_sound_seq();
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
                guard.inf.show_toast(toast_ru, [0.45, 0.92, 0.62, 1.0]);
            }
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
        gear_ui.cursor_px = None;
        gear_ui.panel_open_t = 0.0;
        gear_ui.customize_hovered_slot = None;
        gear_ui.customize_hovered_opt = None;
        gear_ui.customize_hover_stats = None;
        guard.inf.customize_open = false;
        guard.inf.customize_preview = None;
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
    gear_ui.cursor_px = cursor_px;
    let lmb_just = buttons.just_pressed(MouseButton::Left);
    let rmb_just = buttons.just_pressed(MouseButton::Right);

    // Interactive 9-slot hotbar dock inside Backpack (`B`) and Plate Carrier (`G`):
    // click any slot rect, press `1..9`, or scroll the wheel to switch target hotbar slot without closing!
    let mut consumed_dock_click = false;
    if matches!(
        gear_ui.active_panel,
        GearPanelKind::Backpack | GearPanelKind::PlateCarrier
    ) {
        let gui_scale = guard.gui_size.as_deref().map_or(1, |g| g.scale.max(1));
        let hotbar_rects = crate::render::hud_2d::modal_hotbar_slot_rects(win_w, win_h, gui_scale);
        let mut new_slot: Option<u8> = None;
        if lmb_just && let Some(cp) = cursor_px {
            for (idx, rect) in hotbar_rects.iter().enumerate() {
                if rect.contains(cp) {
                    new_slot = Some(idx as u8);
                    consumed_dock_click = true;
                    break;
                }
            }
        }
        let digit_keys = [
            KeyCode::Digit1,
            KeyCode::Digit2,
            KeyCode::Digit3,
            KeyCode::Digit4,
            KeyCode::Digit5,
            KeyCode::Digit6,
            KeyCode::Digit7,
            KeyCode::Digit8,
            KeyCode::Digit9,
        ];
        for (idx, kc) in digit_keys.iter().enumerate() {
            if keys.clear_just_pressed(*kc) {
                new_slot = Some(idx as u8);
            }
        }
        if new_slot.is_none() && turns.abs() > 0.01 {
            let dir: i32 = if turns > 0.0 { -1 } else { 1 };
            new_slot = Some((i32::from(held_slot) + dir).rem_euclid(9) as u8);
        }
        if let Some(target_slot) = new_slot
            && target_slot != held_slot
        {
            held_slot = target_slot;
            if let Some(mut sel) = selected_q.iter_mut().next() {
                sel.set_if_neq(Selected(target_slot));
            }
            let _ = conn.write_packet_fallible(&ServerboundSetCarriedItem {
                slot: u16::from(target_slot),
            });
            cues.write(crate::audio::InterfaceCue {
                clip: "radio/knob_tick.ogg",
                gain: 0.14,
                rate: 1.2,
            });
        }
    }

    match gear_ui.active_panel {
        GearPanelKind::PlateCarrier => {
            let layout = compute_plate_carrier_layout(win_w, win_h);
            let local_gear = active_local_gear(&world_state, &gear_ui, local_id).cloned();
            let mut mouse_equip = false;
            let mut mouse_unequip = false;
            if !consumed_dock_click && let Some(cp) = cursor_px {
                if lmb_just && layout.close_btn.contains(cp) {
                    gear_ui.active_panel = GearPanelKind::None;
                    gear_ui.cursor_px = None;
                    let seq = gear_ui.next_sound_seq();
                    sound_requests.write(PlaySoundRequest {
                        relative_path: vest_velcro_sound(seq).to_owned(),
                    });
                    return;
                }
                if lmb_just && layout.open_bp_btn.contains(cp) {
                    let _ = send_sector0_client_message(
                        &mut conn,
                        &ClientMessage::GearActionRequest(GearActionRequestMsg {
                            action_kind: GEAR_ACTION_OPEN_BACKPACK,
                            param_a: 0,
                            param_b: 0,
                            flags: 0,
                        }),
                    );
                    gear_ui.active_panel = GearPanelKind::Backpack;
                    let seq = gear_ui.next_sound_seq();
                    sound_requests.write(PlaySoundRequest {
                        relative_path: backpack_zip_sound(true, seq).to_owned(),
                    });
                    return;
                }
                for idx in 0..6 {
                    if lmb_just && layout.equip_btns[idx].contains(cp) {
                        gear_ui.selected_row = idx;
                        mouse_equip = true;
                        break;
                    }
                    if lmb_just && layout.unequip_btns[idx].contains(cp) {
                        gear_ui.selected_row = idx;
                        mouse_unequip = true;
                        break;
                    }
                    if layout.row_rects[idx].contains(cp) {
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
                let row = gear_ui.selected_row.min(5);
                if row == 5 {
                    let _ = send_sector0_client_message(
                        &mut conn,
                        &ClientMessage::GearActionRequest(GearActionRequestMsg {
                            action_kind: GEAR_ACTION_TOGGLE_NVG,
                            param_a: 0,
                            param_b: 0,
                            flags: 0,
                        }),
                    );
                    let seq = gear_ui.next_sound_seq();
                    sound_requests.write(PlaySoundRequest {
                        relative_path: gear_row_sound_for_item(5, true, "", seq).to_owned(),
                    });
                } else {
                    let (action_kind, expected_kind, missing_toast) = match row {
                        0 => (
                            GEAR_ACTION_EQUIP_HELMET,
                            sector0_medical::armor_hook::GearItemKind::Helmet,
                            "НЕТ ШЛЕМА В ИНВЕНТАРЕ",
                        ),
                        1 => (
                            GEAR_ACTION_EQUIP_VEST,
                            sector0_medical::armor_hook::GearItemKind::Vest,
                            "НЕТ БРОНЕЖИЛЕТА В ИНВЕНТАРЕ",
                        ),
                        2 => (
                            GEAR_ACTION_SWAP_FRONT_PLATE,
                            sector0_medical::armor_hook::GearItemKind::Plate,
                            "НЕТ БРОНЕПЛИТЫ В ИНВЕНТАРЕ",
                        ),
                        3 => (
                            GEAR_ACTION_SWAP_BACK_PLATE,
                            sector0_medical::armor_hook::GearItemKind::Plate,
                            "НЕТ БРОНЕПЛИТЫ В ИНВЕНТАРЕ",
                        ),
                        _ => (
                            GEAR_ACTION_EQUIP_BACKPACK,
                            sector0_medical::armor_hook::GearItemKind::Backpack,
                            "НЕТ РЮКЗАКА В ИНВЕНТАРЕ",
                        ),
                    };
                    if matches!(row, 2 | 3)
                        && local_gear.as_ref().is_none_or(|g| g.vest_id.is_empty())
                    {
                        guard.inf.push_toast(
                            "СНАЧАЛА НАДЕНЬТЕ БРОНЕЖИЛЕТ",
                            [0.98, 0.72, 0.28, 1.0],
                            ToastKind::Warning,
                            ToastIcon::Warning,
                        );
                    } else if let Some((best_slot, best_id)) =
                        bag.find_best_gear_slot(expected_kind, Some(held_slot))
                    {
                        let _ = send_sector0_client_message(
                            &mut conn,
                            &ClientMessage::GearActionRequest(GearActionRequestMsg {
                                action_kind,
                                param_a: best_slot,
                                param_b: 0,
                                flags: 0,
                            }),
                        );
                        let seq = gear_ui.next_sound_seq();
                        sound_requests.write(PlaySoundRequest {
                            relative_path: gear_row_sound_for_item(row, true, &best_id, seq)
                                .to_owned(),
                        });
                    } else {
                        guard.inf.push_toast(
                            missing_toast,
                            [0.98, 0.72, 0.28, 1.0],
                            ToastKind::Warning,
                            ToastIcon::Warning,
                        );
                    }
                }
            } else if keys.just_pressed(KeyCode::Backspace)
                || keys.just_pressed(KeyCode::Space)
                || mouse_unequip
            {
                let row = gear_ui.selected_row.min(5);
                let action_kind = match row {
                    0 => GEAR_ACTION_UNEQUIP_HELMET,
                    1 => GEAR_ACTION_UNEQUIP_VEST,
                    2 => GEAR_ACTION_REMOVE_FRONT_PLATE,
                    3 => GEAR_ACTION_REMOVE_BACK_PLATE,
                    4 => GEAR_ACTION_UNEQUIP_BACKPACK,
                    _ => GEAR_ACTION_TOGGLE_NVG,
                };
                let worn_id = local_gear
                    .as_ref()
                    .map(|g| match row {
                        0 => g.helmet_id.as_str(),
                        1 => g.vest_id.as_str(),
                        2 => g.front_plate_id.as_str(),
                        3 => g.back_plate_id.as_str(),
                        4 => g.backpack_id.as_str(),
                        _ => "",
                    })
                    .unwrap_or("");
                let _ = send_sector0_client_message(
                    &mut conn,
                    &ClientMessage::GearActionRequest(GearActionRequestMsg {
                        action_kind,
                        param_a: 0,
                        param_b: 0,
                        flags: 0,
                    }),
                );
                let seq = gear_ui.next_sound_seq();
                sound_requests.write(PlaySoundRequest {
                    relative_path: gear_row_sound_for_item(row, false, worn_id, seq).to_owned(),
                });
            }
        }
        GearPanelKind::Backpack => {
            let bp = active_backpack(&world_state, &gear_ui).cloned();
            let local_gear = active_local_gear(&world_state, &gear_ui, local_id);
            let has_backpack = bp.as_ref().is_some_and(|b| !b.backpack_id.is_empty() && b.capacity > 0)
                || local_gear.is_some_and(|g| !g.backpack_id.is_empty());
            let cap = bp
                .as_ref()
                .map(|b| usize::from(b.capacity.clamp(6, 30)))
                .unwrap_or(18);
            let layout = compute_backpack_layout(win_w, win_h, cap, has_backpack);
            let mut mouse_take_bp_slot: Option<usize> = None;
            let mut mouse_deposit_specific_bp: Option<usize> = None;
            let mut mouse_deposit_inv_slot: Option<u8> = None;
            if !consumed_dock_click && let Some(cp) = cursor_px {
                if lmb_just && layout.close_btn.contains(cp) {
                    send_panel_close_packet(GearPanelKind::Backpack, &mut conn);
                    gear_ui.active_panel = GearPanelKind::None;
                    gear_ui.cursor_px = None;
                    let seq = gear_ui.next_sound_seq();
                    sound_requests.write(PlaySoundRequest {
                        relative_path: backpack_zip_sound(false, seq).to_owned(),
                    });
                    return;
                }
                if lmb_just && layout.open_gear_btn.contains(cp) {
                    send_panel_close_packet(GearPanelKind::Backpack, &mut conn);
                    gear_ui.active_panel = GearPanelKind::PlateCarrier;
                    gear_ui.selected_row = 4;
                    let seq = gear_ui.next_sound_seq();
                    sound_requests.write(PlaySoundRequest {
                        relative_path: vest_velcro_sound(seq).to_owned(),
                    });
                    return;
                }
                if has_backpack {
                    for (slot, rect) in layout.cell_rects.iter().enumerate() {
                        if rect.contains(cp) {
                            if lmb_just {
                                gear_ui.selected_bp_slot = slot;
                                mouse_take_bp_slot = Some(slot);
                            } else if rmb_just {
                                gear_ui.selected_bp_slot = slot;
                                mouse_deposit_specific_bp = Some(slot);
                            }
                            break;
                        }
                    }
                    if mouse_take_bp_slot.is_none()
                        && mouse_deposit_specific_bp.is_none()
                        && lmb_just
                    {
                        for (inv_idx, rect) in layout.inv_cell_rects.iter().enumerate() {
                            if rect.contains(cp) {
                                mouse_deposit_inv_slot = Some(inv_idx as u8);
                                break;
                            }
                        }
                    }
                }
            }
            if has_backpack {
                let cols = layout.cols.max(1);
                if keys.just_pressed(KeyCode::ArrowRight) {
                    gear_ui.selected_bp_slot = (gear_ui.selected_bp_slot + 1) % cap;
                } else if keys.just_pressed(KeyCode::ArrowLeft) {
                    gear_ui.selected_bp_slot = (gear_ui.selected_bp_slot + cap - 1) % cap;
                } else if keys.just_pressed(KeyCode::ArrowDown) {
                    gear_ui.selected_bp_slot = (gear_ui.selected_bp_slot + cols) % cap;
                } else if keys.just_pressed(KeyCode::ArrowUp) {
                    gear_ui.selected_bp_slot =
                        (gear_ui.selected_bp_slot + cap - cols.min(cap)) % cap;
                } else if let Some(inv_slot) = mouse_deposit_inv_slot {
                    // 1-click LMB on player inventory cell (0..35) -> auto-deposit into first free backpack slot.
                    let (has_item, item_id_opt) = bag.slot_occupancy_and_item(usize::from(inv_slot));
                    let free_bp = bp.as_ref().and_then(find_first_empty_backpack_slot);
                    match validate_backpack_deposit(has_item, item_id_opt.as_deref(), free_bp.is_some()) {
                        BackpackDepositCheck::Allow => {
                            if let Some(dst_bp) = free_bp {
                                let _ = send_sector0_client_message(
                                    &mut conn,
                                    &ClientMessage::GearActionRequest(GearActionRequestMsg {
                                        action_kind: GEAR_ACTION_BACKPACK_MOVE,
                                        param_a: inv_slot,
                                        param_b: dst_bp,
                                        flags: 0, // inv -> bp
                                    }),
                                );
                                gear_ui.selected_bp_slot = usize::from(dst_bp);
                                gear_ui.transfer_flash_01 = 1.0;
                                gear_ui.transfer_flash_slot = Some(usize::from(dst_bp));
                                let seq = gear_ui.next_sound_seq();
                                let clip = backpack_transfer_sound(
                                    item_id_opt.as_deref().unwrap_or(""),
                                    true,
                                    seq,
                                );
                                cues.write(crate::audio::InterfaceCue {
                                    clip,
                                    gain: 0.18,
                                    rate: 0.96,
                                });
                            }
                        }
                        BackpackDepositCheck::NestedBackpack => {
                            guard.inf.push_toast(
                                "НЕЛЬЗЯ ПОЛОЖИТЬ РЮКЗАК В РЮКЗАК",
                                [0.98, 0.72, 0.28, 1.0],
                                ToastKind::Warning,
                                ToastIcon::Warning,
                            );
                        }
                        BackpackDepositCheck::NonSector0Item => {
                            guard.inf.push_toast(
                                "В РЮКЗАК МОЖНО КЛАСТЬ ТОЛЬКО ПРЕДМЕТЫ SECTOR-0",
                                [0.98, 0.72, 0.28, 1.0],
                                ToastKind::Warning,
                                ToastIcon::Warning,
                            );
                        }
                        BackpackDepositCheck::BackpackFull => {
                            guard.inf.push_toast(
                                "РЮКЗАК ПОЛОН",
                                [0.98, 0.72, 0.28, 1.0],
                                ToastKind::Warning,
                                ToastIcon::Warning,
                            );
                        }
                        BackpackDepositCheck::EmptySlot => {}
                    }
                } else if (keys.just_pressed(KeyCode::Enter) && shift)
                    || mouse_deposit_specific_bp.is_some()
                {
                    let dst_bp = mouse_deposit_specific_bp.unwrap_or(gear_ui.selected_bp_slot);
                    let bp_slot_free = bp.as_ref().is_none_or(|b| {
                        !b.slots.iter().any(|e| usize::from(e.slot_index) == dst_bp)
                    });
                    let (has_item, item_id_opt) = bag.slot_occupancy_and_item(usize::from(held_slot));
                    match validate_backpack_deposit(has_item, item_id_opt.as_deref(), bp_slot_free) {
                        BackpackDepositCheck::Allow => {
                            let _ = send_sector0_client_message(
                                &mut conn,
                                &ClientMessage::GearActionRequest(GearActionRequestMsg {
                                    action_kind: GEAR_ACTION_BACKPACK_MOVE,
                                    param_a: held_slot,
                                    param_b: dst_bp.min(29) as u8,
                                    flags: 0, // inv -> bp
                                }),
                            );
                            gear_ui.transfer_flash_01 = 1.0;
                            gear_ui.transfer_flash_slot = Some(dst_bp);
                            let seq = gear_ui.next_sound_seq();
                            let clip = backpack_transfer_sound(
                                item_id_opt.as_deref().unwrap_or(""),
                                true,
                                seq,
                            );
                            cues.write(crate::audio::InterfaceCue {
                                clip,
                                gain: 0.16,
                                rate: 0.94,
                            });
                        }
                        BackpackDepositCheck::NestedBackpack => {
                            guard.inf.push_toast(
                                "НЕЛЬЗЯ ПОЛОЖИТЬ РЮКЗАК В РЮКЗАК",
                                [0.98, 0.72, 0.28, 1.0],
                                ToastKind::Warning,
                                ToastIcon::Warning,
                            );
                        }
                        BackpackDepositCheck::NonSector0Item => {
                            guard.inf.push_toast(
                                "В РЮКЗАК МОЖНО КЛАСТЬ ТОЛЬКО ПРЕДМЕТЫ SECTOR-0",
                                [0.98, 0.72, 0.28, 1.0],
                                ToastKind::Warning,
                                ToastIcon::Warning,
                            );
                        }
                        BackpackDepositCheck::BackpackFull => {
                            guard.inf.push_toast(
                                "ЯЧЕЙКА РЮКЗАКА ЗАНЯТА",
                                [0.98, 0.72, 0.28, 1.0],
                                ToastKind::Warning,
                                ToastIcon::Warning,
                            );
                        }
                        BackpackDepositCheck::EmptySlot => {}
                    }
                } else if keys.just_pressed(KeyCode::Enter) || mouse_take_bp_slot.is_some() {
                    let src_bp = mouse_take_bp_slot.unwrap_or(gear_ui.selected_bp_slot);
                    let bp_entry = bp
                        .as_ref()
                        .and_then(|b| b.slots.iter().find(|e| usize::from(e.slot_index) == src_bp));
                    if let Some(entry) = bp_entry {
                        if let Some(dst_inv) = bag.first_empty_inv_slot() {
                            let _ = send_sector0_client_message(
                                &mut conn,
                                &ClientMessage::GearActionRequest(GearActionRequestMsg {
                                    action_kind: GEAR_ACTION_BACKPACK_MOVE,
                                    param_a: dst_inv,
                                    param_b: src_bp.min(29) as u8,
                                    flags: 1, // bp -> inv
                                }),
                            );
                            gear_ui.transfer_flash_01 = 1.0;
                            gear_ui.transfer_flash_slot = Some(src_bp);
                            let seq = gear_ui.next_sound_seq();
                            let clip = backpack_transfer_sound(&entry.item_id, false, seq);
                            cues.write(crate::audio::InterfaceCue {
                                clip,
                                gain: 0.16,
                                rate: 1.12,
                            });
                        } else {
                            guard.inf.push_toast(
                                "ИНВЕНТАРЬ ПОЛОН",
                                [0.98, 0.72, 0.28, 1.0],
                                ToastKind::Warning,
                                ToastIcon::Warning,
                            );
                        }
                    }
                }
            }
        }
        GearPanelKind::WeaponCustomize => {
            let prev_slot = gear_ui.customize_slot;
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
            if gear_ui.customize_slot != prev_slot {
                cues.write(crate::audio::InterfaceCue {
                    clip: "weapon/selector_click.ogg",
                    gain: 0.16,
                    rate: 1.15,
                });
            }

            let active_ws = active_weapon_state(&world_state, &guard.inf).cloned();
            let is_creative = bag.is_creative();
            let projected_anchors = active_ws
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
            let live_rail_anchors = latest_customize_rail_anchors();
            let slot_anchors: [Option<[f32; 2]>; 5] =
                std::array::from_fn(|i| live_rail_anchors[i].or(projected_anchors[i]));

            let equipped_ids: [String; 5] = active_ws.as_ref().map_or_else(
                || std::array::from_fn(|_| String::new()),
                |ws| {
                    let mut arr = ws.equipped_attachments.clone();
                    if !ws.mag_id.is_empty() {
                        arr[4] = ws.mag_id.clone();
                    }
                    arr
                },
            );

            let integral_optic = active_ws
                .as_ref()
                .zip(guard.catalog.as_deref())
                .is_some_and(|(ws, cat)| {
                    cat.imported_motion
                        .get(&ws.weapon_id)
                        .is_some_and(|m| m.integral_scope())
                });
            let build_for_slot = |slot_idx: u8| -> (Vec<CustomizeSlotOption>, usize) {
                let Some(ref ws) = active_ws else {
                    let empty = customize_empty_label_ru(slot_idx).to_owned();
                    return (
                        vec![CustomizeSlotOption {
                            label_ru: empty,
                            item_id: String::new(),
                            target_inv_slot: -1,
                            equipped: true,
                            mag_rounds: None,
                        }],
                        0,
                    );
                };
                if slot_idx == 0 && integral_optic {
                    return (
                        vec![CustomizeSlotOption {
                            label_ru: "ВСТРОЕННАЯ ОПТИКА".to_owned(),
                            item_id: equipped_ids[0].clone(),
                            target_inv_slot: -1,
                            equipped: true,
                            mag_rounds: None,
                        }],
                        0,
                    );
                }
                let eq_id = equipped_ids[usize::from(slot_idx.min(4))].as_str();
                let inv_items = guard
                    .catalog
                    .as_deref()
                    .map(|cat| bag.compatible_inventory_attachments(cat, &ws.weapon_id, slot_idx))
                    .unwrap_or_default();
                let cat_ref = guard.catalog.as_deref().and_then(|c| c.catalog.as_ref());
                build_customize_slot_options(
                    cat_ref,
                    &ws.weapon_id,
                    slot_idx,
                    eq_id,
                    ws.mag_count,
                    &inv_items,
                    is_creative,
                )
            };

            let (mut options, mut active_idx) = build_for_slot(gear_ui.customize_slot);
            let mut layout = compute_customize_rail_layout(
                win_w,
                win_h,
                gear_ui.customize_slot,
                &options,
                active_idx,
                slot_anchors,
                Some(gear_ui.customize_chip_centers),
            );
            // Smooth chip screen positions (`1 - exp(-18 * dt)`) so 3D weapon orbit feels buttery.
            let smooth_k = 1.0 - (-18.0 * dt).exp();
            for i in 0..5 {
                let target = layout.raw_chip_centers[i];
                let next = match gear_ui.customize_chip_centers[i] {
                    Some([cx, cy])
                        if cx.is_finite()
                            && cy.is_finite()
                            && (cx - target[0]).hypot(cy - target[1]) < 420.0 =>
                    {
                        [
                            cx + (target[0] - cx) * smooth_k,
                            cy + (target[1] - cy) * smooth_k,
                        ]
                    }
                    _ => target,
                };
                gear_ui.customize_chip_centers[i] = Some(next);
            }
            layout = compute_customize_rail_layout(
                win_w,
                win_h,
                gear_ui.customize_slot,
                &options,
                active_idx,
                slot_anchors,
                Some(gear_ui.customize_chip_centers),
            );

            // Hover detection on all 5 rail chips AND compact option tray rows.
            let mut hovered_slot: Option<u8> = None;
            let mut hovered_opt: Option<usize> = None;
            if let Some(pos) = cursor_px {
                for (i, rect) in layout.option_rects.iter().enumerate() {
                    if rect.contains(pos) {
                        hovered_opt = Some(layout.visible_start + i);
                        break;
                    }
                }
                if hovered_opt.is_none() {
                    for (idx, rect) in layout.chip_rects.iter().enumerate() {
                        if rect.contains(pos) {
                            hovered_slot = Some(idx as u8);
                            break;
                        }
                    }
                }
            }

            let mut swap_target: Option<i8> = None;
            if lmb_just && let Some(pos) = cursor_px {
                if let Some(opt_idx) = hovered_opt {
                    if let Some(opt) = options.get(opt_idx)
                        && !opt.equipped
                    {
                        swap_target = Some(opt.target_inv_slot);
                    }
                } else if let Some(new_slot) = hovered_slot {
                    if new_slot != gear_ui.customize_slot {
                        gear_ui.customize_slot = new_slot;
                        let (new_opts, new_act) = build_for_slot(new_slot);
                        options = new_opts;
                        active_idx = new_act;
                    }
                    cues.write(crate::audio::InterfaceCue {
                        clip: "weapon/selector_click.ogg",
                        gain: 0.16,
                        rate: 1.15,
                    });
                } else if !layout.tray_rect.contains(pos) {
                    let hit_r = 16.0 * layout.scale;
                    let picked_slot = layout
                        .anchor_pts
                        .iter()
                        .enumerate()
                        .filter_map(|(idx, [ax, ay])| {
                            let d = (pos.x - *ax).hypot(pos.y - *ay);
                            (d.is_finite() && d <= hit_r).then_some((idx as u8, d))
                        })
                        .min_by(|a, b| a.1.total_cmp(&b.1))
                        .map(|(idx, _)| idx);
                    if let Some(new_slot) = picked_slot
                        && new_slot != gear_ui.customize_slot
                    {
                        gear_ui.customize_slot = new_slot;
                        let (new_opts, new_act) = build_for_slot(new_slot);
                        options = new_opts;
                        active_idx = new_act;
                        cues.write(crate::audio::InterfaceCue {
                            clip: "weapon/selector_click.ogg",
                            gain: 0.16,
                            rate: 1.15,
                        });
                    }
                }
            }

            // Keyboard / wheel option cycling (RMB is reserved for 3D inspection orbit!).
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
                } else if keys.just_pressed(KeyCode::Backspace)
                    && !(gear_ui.customize_slot == 0 && integral_optic)
                {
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
                guard.inf.trigger_customize_kick();
                sound_requests.write(PlaySoundRequest {
                    relative_path: if target_inv_slot == -1 {
                        "weapon/attach_detach.ogg".to_owned()
                    } else {
                        "weapon/attach_click.ogg".to_owned()
                    },
                });
            }

            // Hover audio + live 3D attachment preview + live Tarkov stat delta bars.
            let next_hover_key = hovered_opt.map(|idx| (gear_ui.customize_slot, idx));
            if next_hover_key.is_some() && next_hover_key != gear_ui.last_hovered_opt {
                cues.write(crate::audio::InterfaceCue {
                    clip: "radio/knob_tick.ogg",
                    gain: 0.12,
                    rate: 1.25,
                });
            }
            gear_ui.last_hovered_opt = next_hover_key;
            gear_ui.customize_hovered_slot = hovered_slot;
            gear_ui.customize_hovered_opt = hovered_opt;

            if let Some(opt_idx) = hovered_opt
                && let Some(opt) = options.get(opt_idx)
            {
                if !opt.equipped {
                    guard.inf.customize_preview =
                        Some((gear_ui.customize_slot, opt.item_id.clone()));
                } else {
                    guard.inf.customize_preview = None;
                }
            } else {
                guard.inf.customize_preview = None;
            }

            let inspect_opt = hovered_opt
                .and_then(|idx| options.get(idx))
                .or_else(|| options.get(active_idx));
            let cat_ref = guard.catalog.as_deref().and_then(|c| c.catalog.as_ref());
            let hover_stats = inspect_opt.map(|opt| {
                let wid = active_ws
                    .as_ref()
                    .map_or("", |ws| ws.weapon_id.as_str());
                compute_customize_hover_stats(
                    cat_ref,
                    wid,
                    &equipped_ids,
                    gear_ui.customize_slot,
                    opt,
                    hovered_opt.is_some() && !opt.equipped,
                )
            });
            gear_ui.customize_hover_stats = hover_stats.clone();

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
                chip_centers: gear_ui.customize_chip_centers,
                equipped_ids,
                hovered_slot,
                hovered_opt,
                hover_stats,
                panel_open_t: gear_ui.panel_open_t,
                viewport_px: [win_w, win_h],
                cursor_px,
                mag_rounds,
                mag_cap,
                elapsed_s: time.elapsed_secs(),
            });
        }
        GearPanelKind::MagPacking => {
            let layout = compute_mag_pack_layout(win_w, win_h);
            if let Some((mag_slot, box_slot)) =
                active_mag_pack(&world_state, &gear_ui).map(|m| (m.mag_slot, m.box_slot))
            {
                let mut click_load = false;
                let mut click_unload = false;
                let mut click_box = false;
                if lmb_just && let Some(cp) = cursor_px {
                    if layout.btn_close.contains(cp) {
                        send_panel_close_packet(GearPanelKind::MagPacking, &mut conn);
                        gear_ui.active_panel = GearPanelKind::None;
                        gear_ui.cursor_px = None;
                        sound_requests.write(PlaySoundRequest {
                            relative_path: "weapon/ammo_box_open.ogg".to_owned(),
                        });
                        return;
                    } else if layout.btn_load.contains(cp) {
                        click_load = true;
                    } else if layout.btn_unload.contains(cp) {
                        click_unload = true;
                    } else if layout.btn_box.contains(cp) {
                        click_box = true;
                    } else if layout.panel.contains(cp) {
                        click_load = true;
                    }
                }
                if keys.just_pressed(KeyCode::Tab) || click_box {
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
                    || click_load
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
                } else if keys.just_pressed(KeyCode::Backspace) || rmb_just || click_unload {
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
        let bp = p.backpack.expect("bp");
        assert_eq!(bp.capacity, 30);
        assert_eq!(bp.slots.len(), 4);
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
    fn gear_equip_action_for_held_item_maps_helmet_vest_backpack_and_plates() {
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

        // Plates equip front on plain RMB and back on Shift+RMB with material-specific slide sounds!
        let ceramic_front =
            gear_equip_action_for_held_item_ex("plate_ceramic_4", false, 0).expect("ceramic front");
        assert_eq!(ceramic_front.0, GEAR_ACTION_SWAP_FRONT_PLATE);
        assert_eq!(ceramic_front.1, "gear/plate_slide_ceramic_1.ogg");

        let steel_back =
            gear_equip_action_for_held_item_ex("plate_steel_5", true, 1).expect("steel back");
        assert_eq!(steel_back.0, GEAR_ACTION_SWAP_BACK_PLATE);
        assert_eq!(steel_back.1, "gear/plate_slide_steel_2.ogg");

        let uhmwpe_front =
            gear_equip_action_for_held_item_ex("plate_uhmwpe_3", false, 2).expect("uhmwpe front");
        assert_eq!(uhmwpe_front.0, GEAR_ACTION_SWAP_FRONT_PLATE);
        assert_eq!(uhmwpe_front.1, "gear/plate_slide_uhmwpe_3.ogg");

        // Weapons, medical items, and empty strings must NOT trigger wearable/plate equip.
        assert_eq!(gear_equip_action_for_held_item("ak12_2023"), None);
        assert_eq!(gear_equip_action_for_held_item("aseptic_bandage"), None);
        assert_eq!(gear_equip_action_for_held_item(""), None);
    }

    #[test]
    fn customize_rail_layout_keeps_five_chips_disjoint_and_tray_compact() {
        let opts = vec![
            CustomizeSlotOption {
                label_ru: "ШТАТНАЯ МЕХАНИКА".to_owned(),
                item_id: String::new(),
                target_inv_slot: -1,
                equipped: true,
                mag_rounds: None,
            },
            CustomizeSlotOption {
                label_ru: "1П87 (ВАЛДАЙ)".to_owned(),
                item_id: "optic_1p87".to_owned(),
                target_inv_slot: -2,
                equipped: false,
                mag_rounds: None,
            },
        ];
        // Even with tightly clustered 3D anchors, repulsion keeps all 5 chips non-overlapping and off the tray.
        let anchors = [
            Some([600.0, 350.0]),
            Some([595.0, 355.0]),
            Some([605.0, 360.0]),
            Some([598.0, 352.0]),
            Some([602.0, 364.0]),
        ];
        let layout = compute_customize_rail_layout(1280.0, 720.0, 0, &opts, 0, anchors, None);
        assert!(
            layout.tray_rect.w <= 310.0,
            "tray must stay compact (~295 px), got {}",
            layout.tray_rect.w
        );
        for i in 0..5 {
            let a = layout.chip_rects[i];
            assert!(a.x >= 0.0 && a.y >= 0.0 && a.x + a.w <= 1280.0 && a.y + a.h <= 720.0);
            // Disjoint from tray.
            let t = layout.tray_rect;
            assert!(a.x + a.w <= t.x || t.x + t.w <= a.x || a.y + a.h <= t.y || t.y + t.h <= a.y);
            for j in (i + 1)..5 {
                let b = layout.chip_rects[j];
                assert!(
                    a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y,
                    "rail chips {i} and {j} overlapped: {a:?} vs {b:?}"
                );
            }
        }
    }

    #[test]
    fn customize_hover_stats_and_gear_armor_badges_match_catalog() {
        let root = crate::vehicle::catalog::default_assets_root();
        let cat = crate::infantry::catalog::ClientWeaponCatalog::load_from_assets(&root);
        let wcat = cat.catalog.as_ref().expect("weapon catalog");
        let equipped: [String; 5] = std::array::from_fn(|_| String::new());
        let opt = CustomizeSlotOption {
            label_ru: attachment_name_ru("grip_rk1_vert"),
            item_id: "grip_rk1_vert".to_owned(),
            target_inv_slot: -2,
            equipped: false,
            mag_rounds: None,
        };
        let stats = compute_customize_hover_stats(Some(wcat), "ak12_2023", &equipped, 2, &opt, true);
        assert_eq!(stats.bars.len(), 4);
        assert_eq!(stats.bars[0].label, "ОТДАЧА");
        assert!(stats.bars[0].delta_good);
        assert_eq!(gear_armor_class_badge("plate_steel_5"), Some("БР5"));
        assert_eq!(gear_armor_class_badge("vest_6b45"), Some("БР2"));
        assert_eq!(gear_armor_class_badge("backpack_raid_large"), None);
    }

    #[test]
    fn backpack_and_plate_carrier_layouts_clear_modal_hotbar_dock() {
        let disjoint = |a: UiRect, b: UiRect| {
            a.x + a.w <= b.x + 0.01
                || b.x + b.w <= a.x + 0.01
                || a.y + a.h <= b.y + 0.01
                || b.y + b.h <= a.y + 0.01
        };
        for (w, h) in [(320.0, 240.0), (640.0, 360.0), (1280.0, 720.0), (3440.0, 1440.0)] {
            let dock_y = crate::render::hud_2d::modal_hotbar_slot_rects(w, h, 1)[0].y;
            let bp = compute_backpack_layout(w, h, 30, true);
            assert!(
                bp.panel.y + bp.panel.h <= dock_y + 1.0,
                "{w}x{h}: backpack bottom {} overlapped dock top {dock_y}",
                bp.panel.y + bp.panel.h
            );
            assert_eq!(bp.cell_rects.len(), 30);
            assert_eq!(bp.inv_cell_rects.len(), 36);
            assert!(bp.panel.x >= 0.0 && bp.panel.x + bp.panel.w <= w + 0.5);
            assert!(bp.panel.y >= 0.0 && bp.panel.y + bp.panel.h <= h + 0.5);
            for (i, r) in bp.inv_cell_rects.iter().enumerate() {
                assert!(
                    r.w > 0.0
                        && r.h > 0.0
                        && r.x >= bp.panel.x - 0.5
                        && r.y >= bp.panel.y - 0.5
                        && r.x + r.w <= bp.panel.x + bp.panel.w + 0.5
                        && r.y + r.h <= bp.panel.y + bp.panel.h + 0.5,
                    "{w}x{h}: inv_cell_rects[{i}] out of panel bounds: {r:?} vs {:?}",
                    bp.panel
                );
                for (j, other) in bp.inv_cell_rects.iter().enumerate().skip(i + 1) {
                    assert!(
                        disjoint(*r, *other),
                        "{w}x{h}: inv cells {i} and {j} overlapped: {r:?} vs {other:?}"
                    );
                }
                for (k, bpr) in bp.cell_rects.iter().enumerate() {
                    assert!(
                        disjoint(*r, *bpr),
                        "{w}x{h}: inv cell {i} overlapped backpack cell {k}: {r:?} vs {bpr:?}"
                    );
                }
            }
            // Hotbar row (0..9) must sit strictly below the 3x9 main inventory grid (9..36).
            assert!(bp.inv_cell_rects[0].y > bp.inv_cell_rects[27].y + bp.inv_cell_rects[27].h);

            let empty_bp = compute_backpack_layout(w, h, 0, false);
            assert!(!empty_bp.has_backpack);
            assert_eq!(empty_bp.inv_cell_rects.len(), 36);

            let pc = compute_plate_carrier_layout(w, h);
            assert!(
                pc.panel.y + pc.panel.h <= dock_y + 1.0,
                "{w}x{h}: plate carrier bottom {} overlapped dock top {dock_y}",
                pc.panel.y + pc.panel.h
            );
        }
    }

    #[test]
    fn backpack_one_click_transfer_and_nested_rejection_and_best_gear_search() {
        let mut occupied = [false; 36];
        occupied[0] = true;
        occupied[1] = true;
        assert_eq!(find_first_empty_inv_slot(&occupied), Some(2));
        assert_eq!(find_first_empty_inv_slot(&[true; 36]), None);

        let bp = sample_qa_gear_preview().backpack.unwrap();
        // Sample preview fills slots 0..4, so first free backpack slot is 4.
        assert_eq!(find_first_empty_backpack_slot(&bp), Some(4));

        // Nested backpack and vanilla non-Sector0 items are rejected cleanly.
        assert_eq!(
            validate_backpack_deposit(true, Some("backpack_raid_large"), true),
            BackpackDepositCheck::NestedBackpack
        );
        assert_eq!(
            validate_backpack_deposit(true, None, true),
            BackpackDepositCheck::NonSector0Item
        );
        assert_eq!(
            validate_backpack_deposit(true, Some("mag_ak12_30"), false),
            BackpackDepositCheck::BackpackFull
        );
        assert_eq!(
            validate_backpack_deposit(false, None, true),
            BackpackDepositCheck::EmptySlot
        );
        assert_eq!(
            validate_backpack_deposit(true, Some("mag_ak12_30"), true),
            BackpackDepositCheck::Allow
        );

        // Best-durability search picks highest durability across slots 0..35 (including non-hotbar!).
        let candidates = [
            (2u8, "plate_ceramic_4", 12.0),
            (19u8, "plate_steel_5", 78.0),
            (24u8, "plate_uhmwpe_3", 45.0),
            (5u8, "helmet_6b47", 45.0),
        ];
        assert_eq!(
            pick_best_gear_slot(
                &candidates,
                sector0_medical::armor_hook::GearItemKind::Plate,
                Some(2)
            ),
            Some((19, "plate_steel_5".to_owned()))
        );
        assert_eq!(
            pick_best_gear_slot(
                &candidates,
                sector0_medical::armor_hook::GearItemKind::Vest,
                Some(0)
            ),
            None
        );
    }

    #[test]
    fn all_gear_ui_audio_clips_exist_on_disk() {
        let sounds_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../client/src/main/resources/assets/sector0/sounds");
        let all_clips = HELMET_BUCKLE_CLIPS
            .iter()
            .chain(VEST_VELCRO_CLIPS.iter())
            .chain(PLATE_CERAMIC_CLIPS.iter())
            .chain(PLATE_STEEL_CLIPS.iter())
            .chain(PLATE_UHMWPE_CLIPS.iter())
            .chain(BACKPACK_ZIP_OPEN_CLIPS.iter())
            .chain(BACKPACK_ZIP_CLOSE_CLIPS.iter())
            .chain(RATTLE_HEAVY_CLIPS.iter())
            .chain(std::iter::once(&"radio/toggle_clunk.ogg"));
        for rel in all_clips {
            let full = sounds_root.join(rel);
            assert!(full.is_file(), "missing gear audio clip on disk: {}", full.display());
        }
    }
}
