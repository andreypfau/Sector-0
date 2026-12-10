use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ballistics::VoxelMaterialClass;
use crate::magazine::MAX_MAG_CAPACITY;

/// Reserved weapon wear hook (all integrity fields stay `1.0` in v1; `shots_fired_total` ticks now).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WeaponWearState {
    pub barrel_integrity_01: f32,
    pub bolt_integrity_01: f32,
    pub gas_block_01: f32,
    pub shots_fired_total: u32,
}

impl Default for WeaponWearState {
    fn default() -> Self {
        Self {
            barrel_integrity_01: 1.0,
            bolt_integrity_01: 1.0,
            gas_block_01: 1.0,
            shots_fired_total: 0,
        }
    }
}

/// Canonical 5 modular weapon attachment slots.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachSlotKind {
    Optic = 0,
    Muzzle = 1,
    Underbarrel = 2,
    TacticalSide = 3,
    Mag = 4,
}

impl AttachSlotKind {
    pub const ALL: [Self; 5] = [
        Self::Optic,
        Self::Muzzle,
        Self::Underbarrel,
        Self::TacticalSide,
        Self::Mag,
    ];

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn wire_tag(self) -> u8 {
        self as u8
    }

    pub const fn from_wire_tag(tag: u8) -> Option<Self> {
        match tag {
            0 => Some(Self::Optic),
            1 => Some(Self::Muzzle),
            2 => Some(Self::Underbarrel),
            3 => Some(Self::TacticalSide),
            4 => Some(Self::Mag),
            _ => None,
        }
    }
}

/// Fire selector mode.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FireMode {
    #[default]
    Semi = 0,
    Auto = 1,
}

impl FireMode {
    pub const fn wire_tag(self) -> u8 {
        self as u8
    }

    pub const fn from_wire_tag(tag: u8) -> Option<Self> {
        match tag {
            0 => Some(Self::Semi),
            1 => Some(Self::Auto),
            _ => None,
        }
    }
}

/// Side-mounted laser / tactical flashlight operating mode.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TacticalMode {
    #[default]
    Off = 0,
    LaserVis = 1,
    LaserIr = 2,
    Flashlight = 3,
    FlashlightLaser = 4,
    IrFlood = 5,
}

impl TacticalMode {
    pub const fn wire_tag(self) -> u8 {
        self as u8
    }

    pub const fn from_wire_tag(tag: u8) -> Option<Self> {
        match tag {
            0 => Some(Self::Off),
            1 => Some(Self::LaserVis),
            2 => Some(Self::LaserIr),
            3 => Some(Self::Flashlight),
            4 => Some(Self::FlashlightLaser),
            5 => Some(Self::IrFlood),
            _ => None,
        }
    }

    pub const fn is_active(self) -> bool {
        !matches!(self, Self::Off)
    }

    pub const fn has_laser(self) -> bool {
        matches!(self, Self::LaserVis | Self::LaserIr | Self::FlashlightLaser)
    }
}

/// Required mount interface strings per slot on a weapon receiver/rail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotInterfaces {
    pub optic: String,
    pub muzzle: String,
    pub underbarrel: String,
    pub tactical_side: String,
    pub mag: String,
}

impl SlotInterfaces {
    pub fn for_slot(&self, slot: AttachSlotKind) -> &str {
        match slot {
            AttachSlotKind::Optic => &self.optic,
            AttachSlotKind::Muzzle => &self.muzzle,
            AttachSlotKind::Underbarrel => &self.underbarrel,
            AttachSlotKind::TacticalSide => &self.tactical_side,
            AttachSlotKind::Mag => &self.mag,
        }
    }
}

/// Factory-equipped attachment IDs per slot on a base rifle.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DefaultAttachments {
    #[serde(default)]
    pub optic: Option<String>,
    #[serde(default)]
    pub muzzle: Option<String>,
    #[serde(default)]
    pub underbarrel: Option<String>,
    #[serde(default)]
    pub tactical_side: Option<String>,
    #[serde(default)]
    pub mag: Option<String>,
}

impl DefaultAttachments {
    pub fn as_array(&self) -> [Option<String>; 5] {
        [
            self.optic.clone(),
            self.muzzle.clone(),
            self.underbarrel.clone(),
            self.tactical_side.clone(),
            self.mag.clone(),
        ]
    }

    pub fn for_slot(&self, slot: AttachSlotKind) -> Option<&str> {
        match slot {
            AttachSlotKind::Optic => self.optic.as_deref(),
            AttachSlotKind::Muzzle => self.muzzle.as_deref(),
            AttachSlotKind::Underbarrel => self.underbarrel.as_deref(),
            AttachSlotKind::TacticalSide => self.tactical_side.as_deref(),
            AttachSlotKind::Mag => self.mag.as_deref(),
        }
    }
}

/// Broad firearm handling category controlling stance, holster speed, and animation posture.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WeaponClass {
    #[default]
    Rifle = 0,
    Sniper = 1,
    Pistol = 2,
}

/// Base firearm specification loaded from `assets/weapons/weapons_catalog.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WeaponDef {
    pub id: String,
    pub display_name: String,
    #[serde(default)]
    pub weapon_class: WeaponClass,
    #[serde(default)]
    pub bolt_action: bool,
    #[serde(default)]
    pub head_pop_unhelmeted: bool,
    pub nation: String,
    pub caliber: String,
    pub proxy_item: String,
    pub length_m: f32,
    pub base_barrel_len_m: f32,
    pub empty_mass_kg: f32,
    pub rpm: f32,
    pub fire_modes: Vec<FireMode>,
    pub has_bolt_hold_open: bool,
    pub chamber_plus_one: bool,
    pub base_ergo: f32,
    pub base_moa: f32,
    pub eject_vel_local_mps: [f32; 3],
    pub base_recoil_v: f32,
    pub base_recoil_h: f32,
    pub recoil_yaw_bias_deg: f32,
    pub recoil_profile_scale: f32,
    pub first_shot_mult: f32,
    pub sustained_mult: f32,
    pub reload_tactical_s: f32,
    pub reload_dry_s: f32,
    pub heat_per_shot: f32,
    pub slot_interfaces: SlotInterfaces,
    pub default_attachments: DefaultAttachments,
    #[serde(default)]
    pub wear_defaults: WeaponWearState,
}

impl WeaponDef {
    /// Minimum milliseconds between consecutive fired rounds for this weapon's cyclic RPM.
    pub fn shot_interval_ms(&self) -> u64 {
        if !self.rpm.is_finite() || self.rpm <= 0.0 {
            return u64::MAX;
        }
        ((60_000.0 / f64::from(self.rpm)).round() as u64).max(1)
    }
}

/// Cartridge / projectile specification synchronized with `sector0_medical::armor_hook`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AmmoDef {
    pub ammo_id: u8,
    pub id: String,
    pub display_name: String,
    pub caliber: String,
    pub muzzle_velocity_mps: f32,
    pub mass_g: f32,
    pub drag_coeff: f32,
    pub flesh_damage: f32,
    pub pen_power: f32,
    pub armor_damage: f32,
    pub bleed_chance: f32,
    pub fracture_chance: f32,
    pub ricochet_mult: f32,
    #[serde(default)]
    pub tracer_rgb: Option<[u8; 3]>,
    pub tracer_ignition_m: f32,
    pub supersonic: bool,
}

impl AmmoDef {
    /// Extracts nominal bore diameter in millimeters from `caliber` (e.g. `"5.45x39"` -> `5.45`).
    pub fn caliber_mm(&self) -> f32 {
        parse_caliber_mm(&self.caliber).unwrap_or(5.56)
    }
}

fn default_ads_eye_relief_z_m() -> f32 {
    0.22
}

/// Modular attachment or magazine specification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AttachmentDef {
    pub id: String,
    pub display_name: String,
    pub slot: AttachSlotKind,
    pub mount_interface: String,
    pub magnification: f32,
    pub ads_fov_mult: f32,
    #[serde(default)]
    pub ocular_lens_radius_u: f32,
    #[serde(default = "default_ads_eye_relief_z_m")]
    pub ads_eye_relief_z_m: f32,
    pub has_backup_irons: bool,
    #[serde(default)]
    pub reticle_texture: Option<String>,
    pub delta_length_m: f32,
    pub flash_mult: f32,
    #[serde(default)]
    pub sound_range_m: Option<f32>,
    #[serde(default)]
    pub subsonic_sound_range_m: Option<f32>,
    pub recoil_v_mult: f32,
    pub recoil_h_mult: f32,
    pub vel_mult: f32,
    pub ergo_delta: f32,
    pub ads_time_mult: f32,
    pub sway_mult: f32,
    pub hipfire_spread_mult: f32,
    pub heat_mult: f32,
    pub reload_time_mult: f32,
    pub capacity: u8,
    #[serde(default)]
    pub tactical_modes: Vec<TacticalMode>,
    #[serde(default)]
    pub laser_vis_rgb: Option<[u8; 3]>,
    pub blinding_flashlight: bool,
    pub ir_illuminator: bool,
}

/// Cardboard ammo pack specification used by the magazine-packing minigame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AmmoBoxDef {
    pub id: String,
    pub display_name: String,
    pub caliber: String,
    pub capacity: u8,
    pub supported_ammo_ids: Vec<u8>,
}

/// Voxel material penetration and ricochet profile.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MaterialBallisticsDef {
    pub material: VoxelMaterialClass,
    pub max_ricochet_deg: f32,
    pub ricochet_base_chance: f32,
    pub pen_cost_per_m: f32,
    pub vel_loss_per_m: f32,
    pub breaks_on_hit: bool,
}

/// Errors returned when loading or validating a `WeaponCatalog`.
#[derive(Debug, Error)]
pub enum WeaponError {
    #[error("invalid weapons catalog JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid weapons catalog data: {0}")]
    Validation(String),
}

/// Complete validated firearm, cartridge, attachment, ammo box, and material catalog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WeaponCatalog {
    pub schema_version: u32,
    pub units_per_meter: f32,
    pub weapons: Vec<WeaponDef>,
    pub ammo: Vec<AmmoDef>,
    pub attachments: Vec<AttachmentDef>,
    #[serde(default)]
    pub ammo_boxes: Vec<AmmoBoxDef>,
    #[serde(default)]
    pub material_ballistics: Vec<MaterialBallisticsDef>,
}

impl WeaponCatalog {
    /// Parses and validates a `weapons_catalog.json` document.
    pub fn load_from_json(raw_json: &str) -> Result<Self, WeaponError> {
        let catalog: Self = serde_json::from_str(raw_json)?;
        catalog.validate()?;
        Ok(catalog)
    }

    pub fn weapon(&self, id: &str) -> Option<&WeaponDef> {
        self.weapons.iter().find(|w| w.id == id)
    }

    pub fn ammo(&self, ammo_id: u8) -> Option<&AmmoDef> {
        self.ammo.iter().find(|a| a.ammo_id == ammo_id)
    }

    pub fn ammo_by_str(&self, id: &str) -> Option<&AmmoDef> {
        self.ammo.iter().find(|a| a.id == id)
    }

    pub fn attachment(&self, id: &str) -> Option<&AttachmentDef> {
        self.attachments.iter().find(|a| a.id == id)
    }

    pub fn ammo_box(&self, id: &str) -> Option<&AmmoBoxDef> {
        self.ammo_boxes.iter().find(|b| b.id == id)
    }

    pub fn material_ballistics(
        &self,
        material: VoxelMaterialClass,
    ) -> Option<&MaterialBallisticsDef> {
        self.material_ballistics
            .iter()
            .find(|m| m.material == material)
    }

    /// Returns `true` iff `mag_id` is a valid magazine attachment compatible with `ammo_id`'s caliber.
    pub fn mag_accepts_ammo(&self, mag_id: &str, ammo_id: u8) -> bool {
        let Some(mag) = self.attachment(mag_id) else {
            return false;
        };
        if mag.slot != AttachSlotKind::Mag {
            return false;
        }
        let Some(ammo) = self.ammo(ammo_id) else {
            return false;
        };
        self.weapons
            .iter()
            .any(|w| w.slot_interfaces.mag == mag.mount_interface && w.caliber == ammo.caliber)
    }

    fn validate(&self) -> Result<(), WeaponError> {
        if self.schema_version == 0 {
            return Err(WeaponError::Validation(
                "schema_version must be >= 1".into(),
            ));
        }
        require_pos_finite(self.units_per_meter, "units_per_meter")?;

        let mut att_ids = HashSet::new();
        for att in &self.attachments {
            validate_attachment(att)?;
            if !att_ids.insert(att.id.as_str()) {
                return Err(WeaponError::Validation(format!(
                    "duplicate attachment id `{}`",
                    att.id
                )));
            }
        }

        let mut ammo_ids = HashSet::new();
        let mut ammo_names = HashSet::new();
        for ammo in &self.ammo {
            validate_ammo(ammo)?;
            if !ammo_ids.insert(ammo.ammo_id) {
                return Err(WeaponError::Validation(format!(
                    "duplicate ammo_id {}",
                    ammo.ammo_id
                )));
            }
            if !ammo_names.insert(ammo.id.as_str()) {
                return Err(WeaponError::Validation(format!(
                    "duplicate ammo string id `{}`",
                    ammo.id
                )));
            }
        }

        let mut weapon_ids = HashSet::new();
        for w in &self.weapons {
            validate_weapon(w, self)?;
            if !weapon_ids.insert(w.id.as_str()) {
                return Err(WeaponError::Validation(format!(
                    "duplicate weapon id `{}`",
                    w.id
                )));
            }
        }

        let mut box_ids = HashSet::new();
        for b in &self.ammo_boxes {
            if b.id.trim().is_empty() {
                return Err(WeaponError::Validation("empty ammo_box id".into()));
            }
            if !box_ids.insert(b.id.as_str()) {
                return Err(WeaponError::Validation(format!(
                    "duplicate ammo_box id `{}`",
                    b.id
                )));
            }
            if b.capacity == 0 {
                return Err(WeaponError::Validation(format!(
                    "ammo_box `{}` capacity must be > 0",
                    b.id
                )));
            }
            for &aid in &b.supported_ammo_ids {
                if !ammo_ids.contains(&aid) {
                    return Err(WeaponError::Validation(format!(
                        "ammo_box `{}` references unknown ammo_id {}",
                        b.id, aid
                    )));
                }
            }
        }

        for mat in &self.material_ballistics {
            require_range_finite(mat.max_ricochet_deg, 0.0, 90.0, "max_ricochet_deg")?;
            require_range_finite(mat.ricochet_base_chance, 0.0, 1.0, "ricochet_base_chance")?;
            require_non_neg_finite(mat.pen_cost_per_m, "pen_cost_per_m")?;
            require_range_finite(mat.vel_loss_per_m, 0.0, 1.0, "vel_loss_per_m")?;
        }

        Ok(())
    }
}

fn validate_weapon(w: &WeaponDef, catalog: &WeaponCatalog) -> Result<(), WeaponError> {
    if w.id.trim().is_empty() {
        return Err(WeaponError::Validation("empty weapon id".into()));
    }
    if w.fire_modes.is_empty() {
        return Err(WeaponError::Validation(format!(
            "weapon `{}` must define at least one fire mode",
            w.id
        )));
    }
    require_pos_finite(w.length_m, "weapon.length_m")?;
    require_pos_finite(w.base_barrel_len_m, "weapon.base_barrel_len_m")?;
    require_pos_finite(w.empty_mass_kg, "weapon.empty_mass_kg")?;
    require_pos_finite(w.rpm, "weapon.rpm")?;
    require_range_finite(w.base_ergo, 0.0, 100.0, "weapon.base_ergo")?;
    require_pos_finite(w.base_moa, "weapon.base_moa")?;
    for v in w.eject_vel_local_mps {
        if !v.is_finite() {
            return Err(WeaponError::Validation(format!(
                "weapon `{}` has non-finite eject_vel_local_mps",
                w.id
            )));
        }
    }
    require_pos_finite(w.base_recoil_v, "weapon.base_recoil_v")?;
    require_non_neg_finite(w.base_recoil_h, "weapon.base_recoil_h")?;
    if !w.recoil_yaw_bias_deg.is_finite() {
        return Err(WeaponError::Validation(format!(
            "weapon `{}` has non-finite recoil_yaw_bias_deg",
            w.id
        )));
    }
    require_pos_finite(w.recoil_profile_scale, "weapon.recoil_profile_scale")?;
    require_pos_finite(w.first_shot_mult, "weapon.first_shot_mult")?;
    require_pos_finite(w.sustained_mult, "weapon.sustained_mult")?;
    require_pos_finite(w.reload_tactical_s, "weapon.reload_tactical_s")?;
    require_pos_finite(w.reload_dry_s, "weapon.reload_dry_s")?;
    require_non_neg_finite(w.heat_per_shot, "weapon.heat_per_shot")?;
    require_range_finite(
        w.wear_defaults.barrel_integrity_01,
        0.0,
        1.0,
        "wear.barrel_integrity_01",
    )?;
    require_range_finite(
        w.wear_defaults.bolt_integrity_01,
        0.0,
        1.0,
        "wear.bolt_integrity_01",
    )?;
    require_range_finite(w.wear_defaults.gas_block_01, 0.0, 1.0, "wear.gas_block_01")?;

    for slot in AttachSlotKind::ALL {
        let iface = w.slot_interfaces.for_slot(slot);
        if iface.trim().is_empty() {
            return Err(WeaponError::Validation(format!(
                "weapon `{}` has empty slot interface for {:?}",
                w.id, slot
            )));
        }
        if let Some(default_id) = w.default_attachments.for_slot(slot) {
            let Some(att) = catalog.attachment(default_id) else {
                return Err(WeaponError::Validation(format!(
                    "weapon `{}` references unknown default attachment `{}`",
                    w.id, default_id
                )));
            };
            if att.slot != slot || att.mount_interface != iface {
                return Err(WeaponError::Validation(format!(
                    "weapon `{}` default attachment `{}` incompatible with slot {:?}",
                    w.id, default_id, slot
                )));
            }
        }
    }
    Ok(())
}

fn validate_ammo(a: &AmmoDef) -> Result<(), WeaponError> {
    if a.ammo_id == 0 {
        return Err(WeaponError::Validation(
            "ammo_id 0 is reserved for empty chamber".into(),
        ));
    }
    if a.id.trim().is_empty() {
        return Err(WeaponError::Validation("empty ammo id".into()));
    }
    let Some(cal_mm) = parse_caliber_mm(&a.caliber) else {
        return Err(WeaponError::Validation(format!(
            "ammo `{}` has invalid caliber `{}`",
            a.id, a.caliber
        )));
    };
    require_pos_finite(cal_mm, "ammo.caliber_mm")?;
    require_pos_finite(a.muzzle_velocity_mps, "ammo.muzzle_velocity_mps")?;
    require_pos_finite(a.mass_g, "ammo.mass_g")?;
    require_non_neg_finite(a.drag_coeff, "ammo.drag_coeff")?;
    require_pos_finite(a.flesh_damage, "ammo.flesh_damage")?;
    require_non_neg_finite(a.pen_power, "ammo.pen_power")?;
    require_non_neg_finite(a.armor_damage, "ammo.armor_damage")?;
    require_range_finite(a.bleed_chance, 0.0, 1.0, "ammo.bleed_chance")?;
    require_range_finite(a.fracture_chance, 0.0, 1.0, "ammo.fracture_chance")?;
    require_non_neg_finite(a.ricochet_mult, "ammo.ricochet_mult")?;
    require_non_neg_finite(a.tracer_ignition_m, "ammo.tracer_ignition_m")?;
    Ok(())
}

fn validate_attachment(att: &AttachmentDef) -> Result<(), WeaponError> {
    if att.id.trim().is_empty() {
        return Err(WeaponError::Validation("empty attachment id".into()));
    }
    if att.mount_interface.trim().is_empty() {
        return Err(WeaponError::Validation(format!(
            "attachment `{}` has empty mount_interface",
            att.id
        )));
    }
    require_pos_finite(att.magnification, "attachment.magnification")?;
    require_pos_finite(att.ads_fov_mult, "attachment.ads_fov_mult")?;
    require_non_neg_finite(att.ocular_lens_radius_u, "attachment.ocular_lens_radius_u")?;
    require_range_finite(
        att.ads_eye_relief_z_m,
        0.05,
        0.60,
        "attachment.ads_eye_relief_z_m",
    )?;
    if !att.delta_length_m.is_finite() {
        return Err(WeaponError::Validation(format!(
            "attachment `{}` has non-finite delta_length_m",
            att.id
        )));
    }
    require_non_neg_finite(att.flash_mult, "attachment.flash_mult")?;
    if let Some(sr) = att.sound_range_m {
        require_pos_finite(sr, "attachment.sound_range_m")?;
    }
    if let Some(ssr) = att.subsonic_sound_range_m {
        require_pos_finite(ssr, "attachment.subsonic_sound_range_m")?;
    }
    require_pos_finite(att.recoil_v_mult, "attachment.recoil_v_mult")?;
    require_pos_finite(att.recoil_h_mult, "attachment.recoil_h_mult")?;
    require_pos_finite(att.vel_mult, "attachment.vel_mult")?;
    if !att.ergo_delta.is_finite() {
        return Err(WeaponError::Validation(format!(
            "attachment `{}` has non-finite ergo_delta",
            att.id
        )));
    }
    require_pos_finite(att.ads_time_mult, "attachment.ads_time_mult")?;
    require_pos_finite(att.sway_mult, "attachment.sway_mult")?;
    require_pos_finite(att.hipfire_spread_mult, "attachment.hipfire_spread_mult")?;
    require_pos_finite(att.heat_mult, "attachment.heat_mult")?;
    require_pos_finite(att.reload_time_mult, "attachment.reload_time_mult")?;
    if att.slot == AttachSlotKind::Mag
        && (att.capacity == 0 || usize::from(att.capacity) > MAX_MAG_CAPACITY)
    {
        return Err(WeaponError::Validation(format!(
            "magazine `{}` capacity {} must be in 1..={}",
            att.id, att.capacity, MAX_MAG_CAPACITY
        )));
    }
    Ok(())
}

fn parse_caliber_mm(caliber: &str) -> Option<f32> {
    let prefix = caliber.split(['x', 'X']).next()?.trim();
    let val = prefix.parse::<f32>().ok()?;
    (val.is_finite() && val > 0.0).then_some(val)
}

fn require_pos_finite(value: f32, field: &str) -> Result<(), WeaponError> {
    if value.is_finite() && value > 0.0 {
        Ok(())
    } else {
        Err(WeaponError::Validation(format!(
            "{field} must be finite and > 0 (got {value})"
        )))
    }
}

fn require_non_neg_finite(value: f32, field: &str) -> Result<(), WeaponError> {
    if value.is_finite() && value >= 0.0 {
        Ok(())
    } else {
        Err(WeaponError::Validation(format!(
            "{field} must be finite and >= 0 (got {value})"
        )))
    }
}

fn require_range_finite(value: f32, min: f32, max: f32, field: &str) -> Result<(), WeaponError> {
    if value.is_finite() && value >= min && value <= max {
        Ok(())
    } else {
        Err(WeaponError::Validation(format!(
            "{field} must be finite in [{min}, {max}] (got {value})"
        )))
    }
}
