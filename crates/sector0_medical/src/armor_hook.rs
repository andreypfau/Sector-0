use crate::damage::{
    AnatomicalHit, BallisticWoundParams, DamageCause, MedicalDamageOutcome,
    apply_anatomical_damage_with_params,
};
use crate::zones::{BodyZone, PlayerMedicalState};

/// Canonical Block 5 wearable/insertable tactical gear item IDs.
pub const GEAR_ID_HELMET_6B47: &str = "helmet_6b47";
pub const GEAR_ID_HELMET_OPSCORE_FAST: &str = "helmet_opscore_fast";
pub const GEAR_ID_VEST_6B45: &str = "vest_6b45";
pub const GEAR_ID_VEST_JPC_AVS: &str = "vest_jpc_avs";
pub const GEAR_ID_PLATE_UHMWPE_3: &str = "plate_uhmwpe_3";
pub const GEAR_ID_PLATE_CERAMIC_4: &str = "plate_ceramic_4";
pub const GEAR_ID_PLATE_STEEL_5: &str = "plate_steel_5";
pub const GEAR_ID_BACKPACK_ASSAULT_SMALL: &str = "backpack_assault_small";
pub const GEAR_ID_BACKPACK_TACTICAL_MED: &str = "backpack_tactical_med";
pub const GEAR_ID_BACKPACK_RAID_LARGE: &str = "backpack_raid_large";

pub const ALL_GEAR_ITEM_IDS: &[&str] = &[
    GEAR_ID_HELMET_6B47,
    GEAR_ID_HELMET_OPSCORE_FAST,
    GEAR_ID_VEST_6B45,
    GEAR_ID_VEST_JPC_AVS,
    GEAR_ID_PLATE_UHMWPE_3,
    GEAR_ID_PLATE_CERAMIC_4,
    GEAR_ID_PLATE_STEEL_5,
    GEAR_ID_BACKPACK_ASSAULT_SMALL,
    GEAR_ID_BACKPACK_TACTICAL_MED,
    GEAR_ID_BACKPACK_RAID_LARGE,
];

/// Armor material class governing durability wear rate, audio/VFX signature, and ricochet feel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ArmorMaterial {
    #[default]
    Aramid = 0,
    Uhmwpe = 1,
    Ceramic = 2,
    Steel = 3,
}

impl ArmorMaterial {
    /// Material destructibility scalar governing ballistic wear
    /// (`base_wear = armor_dmg * 0.55 * d`, amplified near/above ballistic limit).
    #[inline]
    pub const fn destructibility(self) -> f32 {
        match self {
            Self::Steel => 0.36,
            Self::Aramid => 0.50,
            Self::Uhmwpe => 0.52,
            Self::Ceramic => 0.68,
        }
    }

    #[inline]
    pub const fn wire_tag(self) -> u8 {
        self as u8
    }

    #[inline]
    pub const fn from_wire(tag: u8) -> Option<Self> {
        match tag {
            0 => Some(Self::Aramid),
            1 => Some(Self::Uhmwpe),
            2 => Some(Self::Ceramic),
            3 => Some(Self::Steel),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GearItemKind {
    Helmet,
    Vest,
    Plate,
    Backpack,
}

/// Authoritative pure-Rust tactical gear item metadata shared across server & tests.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GearItemSpec {
    pub id: &'static str,
    pub display_name: &'static str,
    pub kind: GearItemKind,
    pub mass_kg: f32,
    pub max_durability: f32,
    pub armor_class: u8,
    pub material: ArmorMaterial,
    pub covers_ears: bool,
    pub nvg_mount: bool,
    pub ear_muffle_gain_hf: f32,
    pub backpack_slots: u8,
    pub default_plate_id: &'static str,
}

pub const GEAR_SPECS: &[GearItemSpec] = &[
    GearItemSpec {
        id: GEAR_ID_HELMET_6B47,
        display_name: "Шлем 6Б47 «Ратник»",
        kind: GearItemKind::Helmet,
        mass_kg: 1.25,
        max_durability: 45.0,
        armor_class: 3,
        material: ArmorMaterial::Aramid,
        covers_ears: true,
        nvg_mount: true,
        ear_muffle_gain_hf: 0.62,
        backpack_slots: 0,
        default_plate_id: "",
    },
    GearItemSpec {
        id: GEAR_ID_HELMET_OPSCORE_FAST,
        display_name: "Шлем Ops-Core FAST MT",
        kind: GearItemKind::Helmet,
        mass_kg: 1.05,
        max_durability: 40.0,
        armor_class: 3,
        material: ArmorMaterial::Uhmwpe,
        covers_ears: false,
        nvg_mount: true,
        ear_muffle_gain_hf: 0.92,
        backpack_slots: 0,
        default_plate_id: "",
    },
    GearItemSpec {
        id: GEAR_ID_VEST_6B45,
        display_name: "Бронежилет 6Б45",
        kind: GearItemKind::Vest,
        mass_kg: 3.60,
        max_durability: 55.0,
        armor_class: 2,
        material: ArmorMaterial::Aramid,
        covers_ears: false,
        nvg_mount: false,
        ear_muffle_gain_hf: 1.0,
        backpack_slots: 0,
        default_plate_id: GEAR_ID_PLATE_CERAMIC_4,
    },
    GearItemSpec {
        id: GEAR_ID_VEST_JPC_AVS,
        display_name: "Плитник JPC / AVS",
        kind: GearItemKind::Vest,
        mass_kg: 1.45,
        max_durability: 40.0,
        armor_class: 2,
        material: ArmorMaterial::Aramid,
        covers_ears: false,
        nvg_mount: false,
        ear_muffle_gain_hf: 1.0,
        backpack_slots: 0,
        default_plate_id: GEAR_ID_PLATE_UHMWPE_3,
    },
    GearItemSpec {
        id: GEAR_ID_PLATE_UHMWPE_3,
        display_name: "Бронеплита СВМПЭ (3 кл.)",
        kind: GearItemKind::Plate,
        mass_kg: 1.35,
        max_durability: 50.0,
        armor_class: 3,
        material: ArmorMaterial::Uhmwpe,
        covers_ears: false,
        nvg_mount: false,
        ear_muffle_gain_hf: 1.0,
        backpack_slots: 0,
        default_plate_id: "",
    },
    GearItemSpec {
        id: GEAR_ID_PLATE_CERAMIC_4,
        display_name: "Бронеплита Керамика (4 кл.)",
        kind: GearItemKind::Plate,
        mass_kg: 2.65,
        max_durability: 60.0,
        armor_class: 4,
        material: ArmorMaterial::Ceramic,
        covers_ears: false,
        nvg_mount: false,
        ear_muffle_gain_hf: 1.0,
        backpack_slots: 0,
        default_plate_id: "",
    },
    GearItemSpec {
        id: GEAR_ID_PLATE_STEEL_5,
        display_name: "Бронеплита Сталь БР5 (5 кл.)",
        kind: GearItemKind::Plate,
        mass_kg: 3.85,
        max_durability: 80.0,
        armor_class: 5,
        material: ArmorMaterial::Steel,
        covers_ears: false,
        nvg_mount: false,
        ear_muffle_gain_hf: 1.0,
        backpack_slots: 0,
        default_plate_id: "",
    },
    GearItemSpec {
        id: GEAR_ID_BACKPACK_ASSAULT_SMALL,
        display_name: "Штурмовой рюкзак (12 яч.)",
        kind: GearItemKind::Backpack,
        mass_kg: 0.95,
        max_durability: 100.0,
        armor_class: 0,
        material: ArmorMaterial::Aramid,
        covers_ears: false,
        nvg_mount: false,
        ear_muffle_gain_hf: 1.0,
        backpack_slots: 12,
        default_plate_id: "",
    },
    GearItemSpec {
        id: GEAR_ID_BACKPACK_TACTICAL_MED,
        display_name: "Тактический рюкзак (21 яч.)",
        kind: GearItemKind::Backpack,
        mass_kg: 1.65,
        max_durability: 100.0,
        armor_class: 0,
        material: ArmorMaterial::Aramid,
        covers_ears: false,
        nvg_mount: false,
        ear_muffle_gain_hf: 1.0,
        backpack_slots: 21,
        default_plate_id: "",
    },
    GearItemSpec {
        id: GEAR_ID_BACKPACK_RAID_LARGE,
        display_name: "Рейдовый рюкзак 6Ш118 (30 яч.)",
        kind: GearItemKind::Backpack,
        mass_kg: 2.60,
        max_durability: 100.0,
        armor_class: 0,
        material: ArmorMaterial::Aramid,
        covers_ears: false,
        nvg_mount: false,
        ear_muffle_gain_hf: 1.0,
        backpack_slots: 30,
        default_plate_id: "",
    },
];

pub fn lookup_gear_spec(id: &str) -> Option<&'static GearItemSpec> {
    GEAR_SPECS.iter().find(|s| s.id == id)
}

pub fn is_gear_item_id(id: &str) -> bool {
    lookup_gear_spec(id).is_some()
}

/// Body-armor plate, soft aramid carrier, or helmet zone specification (GOST / NIJ class `1..6`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArmorZonePlate {
    /// Bitmask indexed by `1 << BodyZone::wire_index()`.
    pub zone_mask: u8,
    pub armor_class: u8,
    pub durability: f32,
    pub max_durability: f32,
    /// Fraction of stopped flesh damage transmitted as blunt trauma (`0.08..0.28`).
    pub blunt_throughput: f32,
    pub material: ArmorMaterial,
    /// For helmets: `true` for 6B47 full-ear shell, `false` for Ops-Core FAST high-cut.
    pub covers_ears: bool,
    /// Max grazing angle from surface tangent (degrees) capable of deflecting rounds (`0` = no ricochet).
    pub ricochet_max_angle_deg: f32,
    /// Peak grazing ricochet probability at shallow angle (`0.0..0.85`).
    pub ricochet_base_chance: f32,
}

impl Default for ArmorZonePlate {
    fn default() -> Self {
        Self {
            zone_mask: 0,
            armor_class: 0,
            durability: 0.0,
            max_durability: 0.0,
            blunt_throughput: 0.16,
            material: ArmorMaterial::Aramid,
            covers_ears: false,
            ricochet_max_angle_deg: 0.0,
            ricochet_base_chance: 0.0,
        }
    }
}

impl ArmorZonePlate {
    #[inline]
    pub const fn zone_bit(zone: BodyZone) -> u8 {
        1u8 << zone.wire_index()
    }

    pub fn from_gear_id(id: &str, durability_override: Option<f32>) -> Option<Self> {
        let spec = lookup_gear_spec(id)?;
        let dur = durability_override
            .filter(|d| d.is_finite())
            .unwrap_or(spec.max_durability)
            .clamp(0.0, spec.max_durability);
        match id {
            GEAR_ID_HELMET_6B47 => Some(Self {
                zone_mask: Self::zone_bit(BodyZone::Head),
                armor_class: spec.armor_class,
                durability: dur,
                max_durability: spec.max_durability,
                blunt_throughput: 0.20,
                material: spec.material,
                covers_ears: true,
                ricochet_max_angle_deg: 20.0,
                ricochet_base_chance: 0.55,
            }),
            GEAR_ID_HELMET_OPSCORE_FAST => Some(Self {
                zone_mask: Self::zone_bit(BodyZone::Head),
                armor_class: spec.armor_class,
                durability: dur,
                max_durability: spec.max_durability,
                blunt_throughput: 0.22,
                material: spec.material,
                covers_ears: false,
                ricochet_max_angle_deg: 18.0,
                ricochet_base_chance: 0.48,
            }),
            GEAR_ID_VEST_6B45 => Some(Self {
                zone_mask: Self::zone_bit(BodyZone::Thorax) | Self::zone_bit(BodyZone::Stomach),
                armor_class: spec.armor_class,
                durability: dur,
                max_durability: spec.max_durability,
                blunt_throughput: 0.22,
                material: spec.material,
                covers_ears: false,
                ricochet_max_angle_deg: 0.0,
                ricochet_base_chance: 0.0,
            }),
            GEAR_ID_VEST_JPC_AVS => Some(Self {
                zone_mask: Self::zone_bit(BodyZone::Thorax),
                armor_class: spec.armor_class,
                durability: dur,
                max_durability: spec.max_durability,
                blunt_throughput: 0.24,
                material: spec.material,
                covers_ears: false,
                ricochet_max_angle_deg: 0.0,
                ricochet_base_chance: 0.0,
            }),
            GEAR_ID_PLATE_UHMWPE_3 => Some(Self {
                zone_mask: Self::zone_bit(BodyZone::Thorax),
                armor_class: spec.armor_class,
                durability: dur,
                max_durability: spec.max_durability,
                blunt_throughput: 0.18,
                material: spec.material,
                covers_ears: false,
                ricochet_max_angle_deg: 0.0,
                ricochet_base_chance: 0.0,
            }),
            GEAR_ID_PLATE_CERAMIC_4 => Some(Self {
                zone_mask: Self::zone_bit(BodyZone::Thorax),
                armor_class: spec.armor_class,
                durability: dur,
                max_durability: spec.max_durability,
                blunt_throughput: 0.14,
                material: spec.material,
                covers_ears: false,
                ricochet_max_angle_deg: 0.0,
                ricochet_base_chance: 0.0,
            }),
            GEAR_ID_PLATE_STEEL_5 => Some(Self {
                zone_mask: Self::zone_bit(BodyZone::Thorax),
                armor_class: spec.armor_class,
                durability: dur,
                max_durability: spec.max_durability,
                blunt_throughput: 0.10,
                material: spec.material,
                covers_ears: false,
                ricochet_max_angle_deg: 14.0,
                ricochet_base_chance: 0.25,
            }),
            _ => None,
        }
    }

    pub fn covers(&self, zone: BodyZone) -> bool {
        (self.zone_mask & (1u8 << zone.wire_index())) != 0
    }

    /// Recalibrated Block 5 GOST/NIJ stop curve against real `weapons_catalog.json` ammo pen values:
    /// Class 2 = `22.0`, Class 3 = `32.0`, Class 4 = `44.5`, Class 5 = `54.0`,
    /// scaled by `(0.42 + 0.58 * dur_ratio)`.
    pub fn effective_stop_threshold(&self) -> f32 {
        if !self.durability.is_finite()
            || !self.max_durability.is_finite()
            || self.durability <= 0.0
            || self.max_durability <= 0.0
        {
            return 0.0;
        }
        let dur_ratio = (self.durability / self.max_durability).clamp(0.0, 1.0);
        let base = match self.armor_class {
            0 => 0.0,
            1 => 14.0,
            2 => 22.0,
            3 => 32.0,
            4 => 44.5,
            5 => 54.0,
            c => f32::from(c) * 10.5,
        };
        base * (0.42 + 0.58 * dur_ratio)
    }
}

/// Complete wearable armor loadout (hidden in 3D medical inspection, evaluated on all damage types).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ArmorLoadout {
    pub helmet: Option<ArmorZonePlate>,
    pub front_plate: Option<ArmorZonePlate>,
    pub back_plate: Option<ArmorZonePlate>,
    pub soft_aramid: Option<ArmorZonePlate>,
}

/// Opposite surface side (`0=Front <-> 1=Back`, `2=Outer <-> 3=Inner`) for exit-wound armor checks.
#[inline]
pub const fn opposite_surface_side(surface_side: u8) -> u8 {
    match surface_side {
        0 => 1,
        1 => 0,
        2 => 3,
        _ => 2,
    }
}

#[inline]
fn helmet_covers_head_subzone(helmet: &ArmorZonePlate, surface_side: u8, surface_v: f32) -> bool {
    let v = if surface_v.is_finite() {
        surface_v.clamp(0.0, 1.0)
    } else {
        0.5
    };
    // Open face (`side == 0` below brow `v <= 0.56`) is unprotected by open-face tactical helmets,
    // while upper forehead/brow (`v > 0.56`) hits the ballistic helmet shell.
    if surface_side == 0 && v <= 0.56 {
        return false;
    }
    // Ears (`side == 2 || side == 3` lower half `v <= 0.52`) are covered only by full-ear shells (6B47), not high-cut FAST!
    if (surface_side == 2 || surface_side == 3) && v <= 0.52 && !helmet.covers_ears {
        return false;
    }
    true
}

impl ArmorLoadout {
    /// Returns `true` if any intact (`durability > 0`) armor plate or helmet covers `(zone, surface_side)`
    /// at default dome/torso height (`surface_v = 0.75`).
    pub fn covers_surface(&self, zone: BodyZone, surface_side: u8) -> bool {
        self.covers_surface_at(zone, surface_side, 0.75)
    }

    /// Exact sub-zone coverage test accounting for open face (`side == 0 && v <= 0.68`) and high-cut ears.
    pub fn covers_surface_at(&self, zone: BodyZone, surface_side: u8, surface_v: f32) -> bool {
        if zone == BodyZone::Head {
            return self.helmet.as_ref().is_some_and(|p| {
                p.covers(zone)
                    && p.durability > 0.0
                    && helmet_covers_head_subzone(p, surface_side, surface_v)
            });
        }
        let aramid = self
            .soft_aramid
            .as_ref()
            .is_some_and(|p| p.covers(zone) && p.durability > 0.0);
        match surface_side {
            0 => {
                self.front_plate
                    .as_ref()
                    .is_some_and(|p| p.covers(zone) && p.durability > 0.0)
                    || aramid
            }
            1 => {
                self.back_plate
                    .as_ref()
                    .is_some_and(|p| p.covers(zone) && p.durability > 0.0)
                    || aramid
            }
            _ => aramid,
        }
    }
}

/// Surface interaction result distinguishing unarmored flesh from stopped/penetrated/ricocheted armor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArmorSurfaceResult {
    /// Struck an unarmored body region (or open face/exposed ear): full flesh impact & blood trace.
    Unarmored,
    /// Struck an armor plate/helmet and was stopped: blunt trauma only, zero bleeding, zero blood trace.
    StoppedByArmor,
    /// Struck an armor plate/helmet and penetrated: plate entry + attenuated flesh wound.
    PenetratedArmor,
    /// Glanced off curved helmet dome or steel plate at shallow grazing angle: 0 flesh damage, 15% dur wear.
    RicochetedOffArmor,
}

impl ArmorSurfaceResult {
    #[inline]
    pub const fn wire_outcome(self) -> Option<u8> {
        match self {
            Self::Unarmored => None,
            Self::StoppedByArmor => Some(0),
            Self::PenetratedArmor => Some(1),
            Self::RicochetedOffArmor => Some(2),
        }
    }
}

/// Pure result of evaluating a `BallisticHitInput` against an `ArmorLoadout` (mutating durability).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EvaluatedArmorHit {
    pub surface: ArmorSurfaceResult,
    /// Whether the opposite (exit) surface of the same zone is covered by intact armor.
    pub exit_armored: bool,
    pub effective_damage: f32,
    pub effective_cause: DamageCause,
    pub effective_caliber_mm: f32,
    pub bleed_chance: f32,
    pub fracture_chance: f32,
    /// Armor material struck (for sparks vs ceramic dust vs aramid puff & audio), `None` if unarmored.
    pub hit_material: Option<ArmorMaterial>,
}

/// Firearm / ballistic impact descriptor passed into `resolve_armored_hit`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BallisticHitInput {
    pub zone: BodyZone,
    /// `0=Front (front_plate/face), 1=Back (back_plate/nape), 2/3=Side (soft_aramid/ears)`.
    pub surface_side: u8,
    pub surface_u: f32,
    pub surface_v: f32,
    pub caliber_mm: f32,
    pub pen_power: f32,
    pub flesh_damage: f32,
    pub armor_damage: f32,
    pub bleed_chance: f32,
    pub fracture_chance: f32,
    pub cause: DamageCause,
}

fn select_plate_mut(
    armor: &mut ArmorLoadout,
    zone: BodyZone,
    surface_side: u8,
    surface_v: f32,
) -> Option<&mut ArmorZonePlate> {
    if zone == BodyZone::Head {
        return armor.helmet.as_mut().filter(|p| {
            p.covers(zone)
                && p.durability > 0.0
                && helmet_covers_head_subzone(p, surface_side, surface_v)
        });
    }
    match surface_side {
        0 => armor
            .front_plate
            .as_mut()
            .filter(|p| p.covers(zone) && p.durability > 0.0)
            .or_else(|| {
                armor
                    .soft_aramid
                    .as_mut()
                    .filter(|p| p.covers(zone) && p.durability > 0.0)
            }),
        1 => armor
            .back_plate
            .as_mut()
            .filter(|p| p.covers(zone) && p.durability > 0.0)
            .or_else(|| {
                armor
                    .soft_aramid
                    .as_mut()
                    .filter(|p| p.covers(zone) && p.durability > 0.0)
            }),
        _ => armor
            .soft_aramid
            .as_mut()
            .filter(|p| p.covers(zone) && p.durability > 0.0),
    }
}

/// Evaluates an incoming ballistic hit against wearable armor plates/helmets at default perpendicular incidence.
pub fn evaluate_armored_hit(armor: &mut ArmorLoadout, hit: BallisticHitInput) -> EvaluatedArmorHit {
    evaluate_armored_hit_with_angle(armor, hit, 90.0, 0.99)
}

/// Evaluates an incoming ballistic hit with true grazing incidence angle (`0°` = parallel skim, `90°` = dead-on)
/// and deterministic `rng_ricochet` in `[0, 1)`, supporting open face, high-cut ears, material destructibility,
/// and helmet / steel grazing ricochets.
pub fn evaluate_armored_hit_with_angle(
    armor: &mut ArmorLoadout,
    hit: BallisticHitInput,
    graze_angle_deg: f32,
    rng_ricochet: f32,
) -> EvaluatedArmorHit {
    let raw_dmg = if hit.flesh_damage.is_finite() {
        hit.flesh_damage.max(0.0)
    } else {
        0.0
    };
    let raw_bleed = if hit.bleed_chance.is_finite() {
        hit.bleed_chance.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let raw_frac = if hit.fracture_chance.is_finite() {
        hit.fracture_chance.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let safe_caliber = if hit.caliber_mm.is_finite() {
        hit.caliber_mm.max(0.0)
    } else {
        0.0
    };
    let safe_angle = if graze_angle_deg.is_finite() {
        graze_angle_deg.clamp(0.0, 90.0)
    } else {
        90.0
    };
    let safe_rng = if rng_ricochet.is_finite() {
        rng_ricochet.clamp(0.0, 1.0)
    } else {
        0.99
    };

    let mut result =
        if let Some(plate) = select_plate_mut(armor, hit.zone, hit.surface_side, hit.surface_v) {
            let mat = plate.material;
            let stop_threshold = plate.effective_stop_threshold();
            let pen = if hit.pen_power.is_finite() {
                hit.pen_power.max(0.0)
            } else {
                0.0
            };
            let raw_armor_dmg = if hit.armor_damage.is_finite() {
                hit.armor_damage.max(0.0)
            } else {
                0.0
            };
            let base_armor_dmg = if raw_armor_dmg > 0.0 {
                (raw_armor_dmg * 0.55 * mat.destructibility()).max(0.25)
            } else {
                0.0
            };
            let pen_ratio = if stop_threshold > 1e-4 {
                (pen / stop_threshold).clamp(0.0, 2.5)
            } else {
                2.5
            };

            // Grazing ricochet on curved helmet dome or steel plate (0 flesh damage, 15% base wear).
            let ric_max_deg = if plate.ricochet_max_angle_deg.is_finite() {
                plate.ricochet_max_angle_deg.clamp(0.0, 45.0)
            } else {
                0.0
            };
            let ric_base = if plate.ricochet_base_chance.is_finite() {
                plate.ricochet_base_chance.clamp(0.0, 0.90)
            } else {
                0.0
            };
            let mut p_ric = 0.0f32;
            if ric_max_deg > 0.0 && ric_base > 0.0 && safe_angle <= ric_max_deg {
                let frac = (1.0 - safe_angle / ric_max_deg).clamp(0.0, 1.0);
                // Heavy overmatch (sniper / AP vs lighter helmet) strongly suppresses ricochet deflection.
                let overmatch_mult = if stop_threshold > 1e-4 && pen >= stop_threshold * 1.50 {
                    0.22
                } else if stop_threshold > 1e-4 && pen >= stop_threshold * 1.35 {
                    0.35
                } else {
                    1.0
                };
                p_ric = (ric_base * frac.powf(0.65) * overmatch_mult).clamp(0.0, 0.90);
                if safe_rng < p_ric {
                    plate.durability = (plate.durability - base_armor_dmg * 0.15).max(0.0);
                    return EvaluatedArmorHit {
                        surface: ArmorSurfaceResult::RicochetedOffArmor,
                        exit_armored: true,
                        effective_damage: 0.0,
                        effective_cause: DamageCause::BluntImpact,
                        effective_caliber_mm: 0.0,
                        bleed_chance: 0.0,
                        fracture_chance: 0.0,
                        hit_material: Some(mat),
                    };
                }
            }

            // Rescale rng conditionally only after an attempted ricochet roll so partial-pen stays uniform.
            let pen_rng = if p_ric > 0.0 {
                ((safe_rng - p_ric) / (1.0 - p_ric).max(1e-4)).clamp(0.0, 1.0)
            } else {
                safe_rng
            };

            let wear_match_mult = if pen_ratio > 0.65 {
                1.0 + 0.45 * ((pen_ratio - 0.65) / 0.50).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let eff_armor_dmg = if base_armor_dmg > 0.0 {
                (base_armor_dmg * wear_match_mult).max(0.25)
            } else {
                0.0
            };
            plate.durability = (plate.durability - eff_armor_dmg).max(0.0);

            const PARTIAL_PEN_MARGIN: f32 = 6.5;
            const PARTIAL_PEN_MAX_CHANCE: f32 = 0.72;
            let penetrated = if pen >= stop_threshold {
                true
            } else if pen > stop_threshold - PARTIAL_PEN_MARGIN {
                let t = ((pen - (stop_threshold - PARTIAL_PEN_MARGIN)) / PARTIAL_PEN_MARGIN)
                    .clamp(0.0, 1.0);
                let p_pen =
                    (t.powf(2.2) * PARTIAL_PEN_MAX_CHANCE).clamp(0.0, PARTIAL_PEN_MAX_CHANCE);
                pen_rng < p_pen
            } else {
                false
            };

            if !penetrated {
                // Stopped by plate/helmet: blunt trauma rises smoothly near the ballistic limit, zero bleed.
                let base_blunt = if plate.blunt_throughput.is_finite() {
                    plate.blunt_throughput.clamp(0.05, 0.35)
                } else {
                    0.16
                };
                let blunt_mult = if pen_ratio > 0.65 {
                    let near = ((pen_ratio - 0.65) / 0.35).clamp(0.0, 1.0);
                    1.0 + 0.85 * near.powf(1.35)
                } else {
                    1.0
                };
                let blunt = (raw_dmg * base_blunt * blunt_mult).clamp(0.0, raw_dmg * 0.65);
                EvaluatedArmorHit {
                    surface: ArmorSurfaceResult::StoppedByArmor,
                    exit_armored: true,
                    effective_damage: blunt,
                    effective_cause: DamageCause::BluntImpact,
                    effective_caliber_mm: 0.0,
                    bleed_chance: 0.0,
                    fracture_chance: 0.0,
                    hit_material: Some(mat),
                }
            } else {
                // Penetrated plate/helmet: energy bleed-off rises smoothly near the ballistic limit
                // so borderline penetrations (e.g. 5.45 PP vs intact 6B47) still absorb substantial
                // energy while overmatching AP/sniper rounds retain full lethality.
                let ratio = (stop_threshold / pen.max(1.0)).clamp(0.0, 1.0);
                let atten = (1.0 - 0.34 * ratio * ratio).clamp(0.58, 1.0);
                EvaluatedArmorHit {
                    surface: ArmorSurfaceResult::PenetratedArmor,
                    exit_armored: false,
                    effective_damage: (raw_dmg * atten).max(0.0),
                    effective_cause: hit.cause,
                    effective_caliber_mm: safe_caliber,
                    bleed_chance: raw_bleed,
                    fracture_chance: raw_frac,
                    hit_material: Some(mat),
                }
            }
        } else {
            EvaluatedArmorHit {
                surface: ArmorSurfaceResult::Unarmored,
                exit_armored: false,
                effective_damage: raw_dmg,
                effective_cause: hit.cause,
                effective_caliber_mm: safe_caliber,
                bleed_chance: raw_bleed,
                fracture_chance: raw_frac,
                hit_material: None,
            }
        };

    if result.surface != ArmorSurfaceResult::StoppedByArmor
        && result.surface != ArmorSurfaceResult::RicochetedOffArmor
    {
        result.exit_armored = armor.covers_surface_at(
            hit.zone,
            opposite_surface_side(hit.surface_side),
            hit.surface_v,
        );
    }
    result
}

/// Evaluates non-ballistic environmental armor mitigation (`Blast`, `Backblast`, `BluntImpact`, `Fire`),
/// applying realistic durability wear and returning `(mitigated_damage, hit_material)`.
pub fn evaluate_environmental_armor_mitigation(
    armor: &mut ArmorLoadout,
    zone: BodyZone,
    surface_side: u8,
    surface_v: f32,
    cause: DamageCause,
    raw_damage: f32,
) -> (f32, Option<ArmorMaterial>) {
    if !raw_damage.is_finite() || raw_damage <= 0.0 {
        return (0.0, None);
    }
    let plate = if zone == BodyZone::Head
        && matches!(
            cause,
            DamageCause::Blast | DamageCause::Backblast | DamageCause::Fire
        ) {
        // Area hazards engulf the helmet dome regardless of default face-center `surface_v`.
        armor
            .helmet
            .as_mut()
            .filter(|p| p.covers(zone) && p.durability > 0.0)
    } else {
        select_plate_mut(armor, zone, surface_side, surface_v)
    };
    let Some(plate) = plate else {
        return (raw_damage, None);
    };
    let mat = plate.material;
    let (mult, dur_scale) = match cause {
        DamageCause::Blast | DamageCause::Backblast => {
            if zone == BodyZone::Head {
                (0.78, 0.08)
            } else {
                (0.72, 0.10)
            }
        }
        DamageCause::BluntImpact => {
            let m = match plate.armor_class {
                4..=6 => 0.55,
                _ => 0.65,
            };
            (m, 0.06)
        }
        DamageCause::Fire => {
            if zone == BodyZone::Thorax || zone == BodyZone::Stomach {
                (0.60, 0.04)
            } else {
                (0.82, 0.03)
            }
        }
        _ => (1.0, 0.0),
    };
    if dur_scale > 0.0 {
        let wear = (raw_damage * dur_scale * mat.destructibility()).clamp(0.05, 6.0);
        plate.durability = (plate.durability - wear).max(0.0);
    }
    (raw_damage * mult, Some(mat))
}

/// Evaluates an incoming ballistic hit against wearable armor plates/helmets and routes
/// penetrated or blunt-throughput damage into `PlayerMedicalState`, returning both outcome & armor telemetry.
pub fn resolve_armored_hit_detailed(
    state: &mut PlayerMedicalState,
    armor: &mut ArmorLoadout,
    hit: BallisticHitInput,
    rng_unit: f32,
) -> (MedicalDamageOutcome, EvaluatedArmorHit) {
    let anat = AnatomicalHit {
        zone: hit.zone,
        surface_side: hit.surface_side,
        surface_u: hit.surface_u,
        surface_v: hit.surface_v,
    };
    let eval = evaluate_armored_hit(armor, hit);
    let wound_params = BallisticWoundParams {
        bleed_chance: eval.bleed_chance,
        fracture_chance: eval.fracture_chance,
        rng_unit: if matches!(
            eval.surface,
            ArmorSurfaceResult::StoppedByArmor | ArmorSurfaceResult::RicochetedOffArmor
        ) {
            0.99
        } else {
            rng_unit
        },
    };
    let outcome = apply_anatomical_damage_with_params(
        state,
        anat,
        eval.effective_damage,
        eval.effective_cause,
        eval.effective_caliber_mm,
        0.0,
        0.0,
        wound_params.rng_unit,
        Some(wound_params),
    );
    (outcome, eval)
}

/// Evaluates an incoming ballistic hit against wearable armor plates/helmets and routes
/// penetrated or blunt-throughput damage into `PlayerMedicalState`.
pub fn resolve_armored_hit(
    state: &mut PlayerMedicalState,
    armor: &mut ArmorLoadout,
    hit: BallisticHitInput,
    rng_unit: f32,
) -> MedicalDamageOutcome {
    resolve_armored_hit_detailed(state, armor, hit, rng_unit).0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zones::LifeState;

    fn ballistic_hit(
        zone: BodyZone,
        surface_side: u8,
        surface_v: f32,
        caliber_mm: f32,
        pen_power: f32,
        flesh_damage: f32,
        armor_damage: f32,
    ) -> BallisticHitInput {
        BallisticHitInput {
            zone,
            surface_side,
            surface_u: 0.5,
            surface_v,
            caliber_mm,
            pen_power,
            flesh_damage,
            armor_damage,
            bleed_chance: 0.65,
            fracture_chance: 0.35,
            cause: DamageCause::Ballistic,
        }
    }

    #[test]
    fn sniper_rounds_penetrate_helmets_and_plates_and_suppress_ricochet() {
        let mut helm_338 = ArmorLoadout {
            helmet: ArmorZonePlate::from_gear_id(GEAR_ID_HELMET_6B47, None),
            ..ArmorLoadout::default()
        };
        let fmj_338_head = ballistic_hit(BodyZone::Head, 0, 0.82, 8.6, 47.0, 118.0, 64.0);
        assert_eq!(
            evaluate_armored_hit(&mut helm_338, fmj_338_head).surface,
            ArmorSurfaceResult::PenetratedArmor
        );

        let mut plate4_338 = ArmorLoadout {
            front_plate: ArmorZonePlate::from_gear_id(GEAR_ID_PLATE_CERAMIC_4, None),
            ..ArmorLoadout::default()
        };
        let fmj_338_chest = ballistic_hit(BodyZone::Thorax, 0, 0.5, 8.6, 47.0, 118.0, 64.0);
        assert_eq!(
            evaluate_armored_hit(&mut plate4_338, fmj_338_chest).surface,
            ArmorSurfaceResult::PenetratedArmor
        );

        // 7.62x54R LPS pierces Class 3 helmet cleanly, rolls Tarkov partial-pen on fresh Class 4,
        // and even if stopped on shot 1 delivers elevated backface trauma + shatters ceramic for shot 2.
        let mut helm_54r = ArmorLoadout {
            helmet: ArmorZonePlate::from_gear_id(GEAR_ID_HELMET_6B47, None),
            ..ArmorLoadout::default()
        };
        let lps_head = ballistic_hit(BodyZone::Head, 0, 0.82, 7.62, 42.0, 94.0, 54.0);
        assert_eq!(
            evaluate_armored_hit(&mut helm_54r, lps_head).surface,
            ArmorSurfaceResult::PenetratedArmor
        );

        let mut plate4_lucky = ArmorLoadout {
            front_plate: ArmorZonePlate::from_gear_id(GEAR_ID_PLATE_CERAMIC_4, None),
            ..ArmorLoadout::default()
        };
        let lps_chest = ballistic_hit(BodyZone::Thorax, 0, 0.5, 7.62, 42.0, 94.0, 54.0);
        assert_eq!(
            evaluate_armored_hit_with_angle(&mut plate4_lucky, lps_chest, 90.0, 0.10).surface,
            ArmorSurfaceResult::PenetratedArmor
        );

        let mut plate4_stopped = ArmorLoadout {
            front_plate: ArmorZonePlate::from_gear_id(GEAR_ID_PLATE_CERAMIC_4, None),
            ..ArmorLoadout::default()
        };
        let shot1 = evaluate_armored_hit_with_angle(&mut plate4_stopped, lps_chest, 90.0, 0.90);
        assert_eq!(shot1.surface, ArmorSurfaceResult::StoppedByArmor);
        assert!(shot1.effective_damage > 94.0 * 0.14 * 1.4);
        assert_eq!(
            evaluate_armored_hit(&mut plate4_stopped, lps_chest).surface,
            ArmorSurfaceResult::PenetratedArmor
        );

        // .338 AP & 7.62x54R SNB pierce Class 5 steel cleanly.
        let mut steel5 = ArmorLoadout {
            front_plate: ArmorZonePlate::from_gear_id(GEAR_ID_PLATE_STEEL_5, None),
            ..ArmorLoadout::default()
        };
        let ap_338_chest = ballistic_hit(BodyZone::Thorax, 0, 0.5, 8.6, 72.0, 112.0, 88.0);
        assert_eq!(
            evaluate_armored_hit(&mut steel5, ap_338_chest).surface,
            ArmorSurfaceResult::PenetratedArmor
        );

        // Overmatch suppresses grazing helmet ricochet, and direct hits (>20 deg) never ricochet.
        let mut helm_overmatch = ArmorLoadout {
            helmet: ArmorZonePlate::from_gear_id(GEAR_ID_HELMET_6B47, None),
            ..ArmorLoadout::default()
        };
        let ap_338_head = ballistic_hit(BodyZone::Head, 0, 0.82, 8.6, 72.0, 112.0, 88.0);
        assert_eq!(
            evaluate_armored_hit_with_angle(&mut helm_overmatch, ap_338_head, 12.0, 0.10).surface,
            ArmorSurfaceResult::PenetratedArmor
        );
        let mut helm_direct = ArmorLoadout {
            helmet: ArmorZonePlate::from_gear_id(GEAR_ID_HELMET_6B47, None),
            ..ArmorLoadout::default()
        };
        assert_ne!(
            evaluate_armored_hit_with_angle(&mut helm_direct, fmj_338_head, 25.0, 0.01).surface,
            ArmorSurfaceResult::RicochetedOffArmor
        );
    }

    #[test]
    fn shotgun_point_blank_defeats_soft_armor_and_cracks_ceramic_while_distant_is_stopped() {
        // Point-blank 12g slug (pen 35) pierces Class 2 soft vest & Class 3 helmet, and cracks Class 4 ceramic.
        let slug_chest = ballistic_hit(BodyZone::Thorax, 0, 0.5, 18.5, 35.0, 110.0, 48.0);
        let slug_head = ballistic_hit(BodyZone::Head, 0, 0.82, 18.5, 35.0, 110.0, 48.0);

        let mut soft_vest = ArmorLoadout {
            soft_aramid: ArmorZonePlate::from_gear_id(GEAR_ID_VEST_JPC_AVS, None),
            ..ArmorLoadout::default()
        };
        assert_eq!(
            evaluate_armored_hit(&mut soft_vest, slug_chest).surface,
            ArmorSurfaceResult::PenetratedArmor
        );

        let mut helm = ArmorLoadout {
            helmet: ArmorZonePlate::from_gear_id(GEAR_ID_HELMET_6B47, None),
            ..ArmorLoadout::default()
        };
        assert_eq!(
            evaluate_armored_hit(&mut helm, slug_head).surface,
            ArmorSurfaceResult::PenetratedArmor
        );

        let mut ceramic = ArmorLoadout {
            front_plate: ArmorZonePlate::from_gear_id(GEAR_ID_PLATE_CERAMIC_4, None),
            ..ArmorLoadout::default()
        };
        let s1 = evaluate_armored_hit(&mut ceramic, slug_chest);
        assert_eq!(s1.surface, ArmorSurfaceResult::StoppedByArmor);
        assert!(s1.effective_damage > 110.0 * 0.14);
        assert!(ceramic.front_plate.unwrap().durability < 42.0);
        let _s2 = evaluate_armored_hit(&mut ceramic, slug_chest);
        assert_eq!(
            evaluate_armored_hit(&mut ceramic, slug_chest).surface,
            ArmorSurfaceResult::PenetratedArmor
        );

        // Point-blank 8-pellet 12g buckshot bursts shred Class 2 soft vest & Class 3 helmet and crack Class 4 ceramic.
        let buck_close_chest = ballistic_hit(BodyZone::Thorax, 0, 0.5, 8.4, 16.0, 34.0, 12.0);
        let buck_close_head = ballistic_hit(BodyZone::Head, 0, 0.82, 8.4, 16.0, 34.0, 12.0);

        let mut jpc = ArmorLoadout {
            soft_aramid: ArmorZonePlate::from_gear_id(GEAR_ID_VEST_JPC_AVS, None),
            ..ArmorLoadout::default()
        };
        let mut jpc_breaches = 0usize;
        for _ in 0..16 {
            let ev = evaluate_armored_hit_with_angle(&mut jpc, buck_close_chest, 90.0, 0.50);
            if matches!(
                ev.surface,
                ArmorSurfaceResult::PenetratedArmor | ArmorSurfaceResult::Unarmored
            ) {
                jpc_breaches += 1;
            }
        }
        assert!(jpc_breaches > 0);
        assert_eq!(jpc.soft_aramid.unwrap().durability, 0.0);

        let mut fast = ArmorLoadout {
            helmet: ArmorZonePlate::from_gear_id(GEAR_ID_HELMET_OPSCORE_FAST, None),
            ..ArmorLoadout::default()
        };
        let mut fast_breaches = 0usize;
        for _ in 0..16 {
            let ev = evaluate_armored_hit_with_angle(&mut fast, buck_close_head, 90.0, 0.50);
            if matches!(
                ev.surface,
                ArmorSurfaceResult::PenetratedArmor | ArmorSurfaceResult::Unarmored
            ) {
                fast_breaches += 1;
            }
        }
        assert!(fast_breaches > 0);
        assert_eq!(fast.helmet.unwrap().durability, 0.0);

        let mut cer_buck = ArmorLoadout {
            front_plate: ArmorZonePlate::from_gear_id(GEAR_ID_PLATE_CERAMIC_4, None),
            ..ArmorLoadout::default()
        };
        let mut total_blunt = 0.0f32;
        for _ in 0..8 {
            let ev = evaluate_armored_hit_with_angle(&mut cer_buck, buck_close_chest, 90.0, 0.50);
            total_blunt += ev.effective_damage;
        }
        assert!(cer_buck.front_plate.unwrap().durability < 28.0);
        assert!(total_blunt > 35.0);

        // Distant buckshot (low velocity/pen) is safely stopped by Class 3 helmet & Class 4 plate.
        let buck_far_head = ballistic_hit(BodyZone::Head, 0, 0.82, 8.4, 5.0, 10.0, 2.0);
        let buck_far_chest = ballistic_hit(BodyZone::Thorax, 0, 0.5, 8.4, 5.0, 10.0, 2.0);
        let mut helm_far = ArmorLoadout {
            helmet: ArmorZonePlate::from_gear_id(GEAR_ID_HELMET_6B47, None),
            ..ArmorLoadout::default()
        };
        let mut plate4_far = ArmorLoadout {
            front_plate: ArmorZonePlate::from_gear_id(GEAR_ID_PLATE_CERAMIC_4, None),
            ..ArmorLoadout::default()
        };
        for _ in 0..3 {
            assert_eq!(
                evaluate_armored_hit_with_angle(&mut helm_far, buck_far_head, 90.0, 0.05).surface,
                ArmorSurfaceResult::StoppedByArmor
            );
            assert_eq!(
                evaluate_armored_hit_with_angle(&mut plate4_far, buck_far_chest, 90.0, 0.05)
                    .surface,
                ArmorSurfaceResult::StoppedByArmor
            );
        }
        assert!(helm_far.helmet.unwrap().durability > 42.0);
        assert!(plate4_far.front_plate.unwrap().durability > 55.0);
    }

    #[test]
    fn pistol_9x19_pst_stopped_by_class_3_4_5_plates_and_ceramic_wears_on_545_pp() {
        let pst = ballistic_hit(BodyZone::Thorax, 0, 0.5, 9.0, 20.0, 54.0, 26.0);
        for plate_id in [
            GEAR_ID_PLATE_UHMWPE_3,
            GEAR_ID_PLATE_CERAMIC_4,
            GEAR_ID_PLATE_STEEL_5,
        ] {
            let mut armor = ArmorLoadout {
                front_plate: ArmorZonePlate::from_gear_id(plate_id, None),
                ..ArmorLoadout::default()
            };
            let ev = evaluate_armored_hit_with_angle(&mut armor, pst, 90.0, 0.01);
            assert_eq!(ev.surface, ArmorSurfaceResult::StoppedByArmor);
            assert_eq!(ev.bleed_chance, 0.0);

            let mut med = PlayerMedicalState::default();
            let mut fresh = ArmorLoadout {
                front_plate: ArmorZonePlate::from_gear_id(plate_id, None),
                ..ArmorLoadout::default()
            };
            let out = resolve_armored_hit(&mut med, &mut fresh, pst, 0.05);
            assert_eq!(out.life_state, LifeState::Alive);
            assert!(med.zone(BodyZone::Thorax).hp > 70.0);
            assert!(!med.zone(BodyZone::Thorax).bleeding);
        }

        // Class 4 ceramic stops initial 5.45 PP shots while cracking, then yields on follow-up shot 3.
        let pp_545 = ballistic_hit(BodyZone::Thorax, 0, 0.5, 5.45, 34.0, 46.0, 38.0);
        let mut ceramic = ArmorLoadout {
            front_plate: ArmorZonePlate::from_gear_id(GEAR_ID_PLATE_CERAMIC_4, None),
            ..ArmorLoadout::default()
        };
        assert_eq!(
            evaluate_armored_hit(&mut ceramic, pp_545).surface,
            ArmorSurfaceResult::StoppedByArmor
        );
        assert_eq!(
            evaluate_armored_hit(&mut ceramic, pp_545).surface,
            ArmorSurfaceResult::StoppedByArmor
        );
        assert_eq!(
            evaluate_armored_hit(&mut ceramic, pp_545).surface,
            ArmorSurfaceResult::PenetratedArmor
        );
    }

    #[test]
    fn open_face_high_cut_ears_grazing_ricochet_and_nan_guards() {
        let mut helm_6b47 = ArmorLoadout {
            helmet: ArmorZonePlate::from_gear_id(GEAR_ID_HELMET_6B47, None),
            ..ArmorLoadout::default()
        };
        let mut helm_fast = ArmorLoadout {
            helmet: ArmorZonePlate::from_gear_id(GEAR_ID_HELMET_OPSCORE_FAST, None),
            ..ArmorLoadout::default()
        };
        let face_hit = ballistic_hit(BodyZone::Head, 0, 0.42, 9.0, 20.0, 54.0, 26.0);
        let ear_hit = ballistic_hit(BodyZone::Head, 2, 0.40, 9.0, 20.0, 54.0, 26.0);
        let dome_hit = ballistic_hit(BodyZone::Head, 0, 0.82, 9.0, 20.0, 54.0, 26.0);

        assert_eq!(
            evaluate_armored_hit(&mut helm_6b47, face_hit).surface,
            ArmorSurfaceResult::Unarmored
        );
        assert_eq!(
            evaluate_armored_hit(&mut helm_6b47, ear_hit).surface,
            ArmorSurfaceResult::StoppedByArmor
        );
        assert_eq!(
            evaluate_armored_hit(&mut helm_fast, ear_hit).surface,
            ArmorSurfaceResult::Unarmored
        );

        let ric = evaluate_armored_hit_with_angle(&mut helm_6b47, dome_hit, 12.0, 0.10);
        assert_eq!(ric.surface, ArmorSurfaceResult::RicochetedOffArmor);
        assert_eq!(ric.effective_damage, 0.0);

        // Back-of-helmet hit with NaN/Inf fields exercises plate-path finiteness guards.
        let nan_hit = ballistic_hit(
            BodyZone::Head,
            1,
            f32::NAN,
            f32::INFINITY,
            f32::NAN,
            f32::NAN,
            f32::INFINITY,
        );
        let nan_eval =
            evaluate_armored_hit_with_angle(&mut helm_6b47, nan_hit, f32::NAN, f32::INFINITY);
        assert!(nan_eval.effective_damage.is_finite());
        assert!(nan_eval.effective_caliber_mm.is_finite());
        assert!(helm_6b47.helmet.unwrap().durability.is_finite());
    }

    #[test]
    fn helmet_mitigates_blast_backblast_and_fire_at_default_surface_v() {
        for (gear_id, expected_mat) in [
            (GEAR_ID_HELMET_6B47, ArmorMaterial::Aramid),
            (GEAR_ID_HELMET_OPSCORE_FAST, ArmorMaterial::Uhmwpe),
        ] {
            let mut loadout = ArmorLoadout {
                helmet: ArmorZonePlate::from_gear_id(gear_id, None),
                ..ArmorLoadout::default()
            };

            // Blast at default face-center v = 0.5 must still be mitigated by the worn helmet.
            let dur0 = loadout.helmet.unwrap().durability;
            let (blast_dmg, blast_mat) = evaluate_environmental_armor_mitigation(
                &mut loadout,
                BodyZone::Head,
                0,
                0.5,
                DamageCause::Blast,
                40.0,
            );
            let dur1 = loadout.helmet.unwrap().durability;
            assert!((blast_dmg - 40.0 * 0.78).abs() < 1e-3);
            assert_eq!(blast_mat, Some(expected_mat));
            assert!(dur1 < dur0, "{gear_id} blast must degrade helmet durability");

            // Backblast at default v = 0.5 must be mitigated and wear durability.
            let (bb_dmg, bb_mat) = evaluate_environmental_armor_mitigation(
                &mut loadout,
                BodyZone::Head,
                0,
                0.5,
                DamageCause::Backblast,
                30.0,
            );
            let dur2 = loadout.helmet.unwrap().durability;
            assert!((bb_dmg - 30.0 * 0.78).abs() < 1e-3);
            assert_eq!(bb_mat, Some(expected_mat));
            assert!(dur2 < dur1, "{gear_id} backblast must degrade helmet durability");

            // Fire at default v = 0.5 must be mitigated and wear durability.
            let (fire_dmg, fire_mat) = evaluate_environmental_armor_mitigation(
                &mut loadout,
                BodyZone::Head,
                0,
                0.5,
                DamageCause::Fire,
                25.0,
            );
            let dur3 = loadout.helmet.unwrap().durability;
            assert!((fire_dmg - 25.0 * 0.82).abs() < 1e-3);
            assert_eq!(fire_mat, Some(expected_mat));
            assert!(dur3 < dur2, "{gear_id} fire must degrade helmet durability");

            // Non-blast/fire BluntImpact to open face (side 0, v = 0.5) stays unarmored.
            let (blunt_dmg, blunt_mat) = evaluate_environmental_armor_mitigation(
                &mut loadout,
                BodyZone::Head,
                0,
                0.5,
                DamageCause::BluntImpact,
                20.0,
            );
            assert!((blunt_dmg - 20.0).abs() < 1e-3);
            assert_eq!(blunt_mat, None);
            assert_eq!(loadout.helmet.unwrap().durability, dur3);
        }

        // Broken 0-durability helmet offers no protection against Blast, Backblast, or Fire.
        let mut broken = ArmorLoadout {
            helmet: ArmorZonePlate::from_gear_id(GEAR_ID_HELMET_6B47, Some(0.0)),
            ..ArmorLoadout::default()
        };
        for cause in [DamageCause::Blast, DamageCause::Backblast, DamageCause::Fire] {
            let (dmg, mat) = evaluate_environmental_armor_mitigation(
                &mut broken,
                BodyZone::Head,
                0,
                0.5,
                cause,
                40.0,
            );
            assert!((dmg - 40.0).abs() < 1e-3);
            assert_eq!(mat, None);
        }
    }
}
