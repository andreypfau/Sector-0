use crate::damage::{
    AnatomicalHit, BallisticWoundParams, DamageCause, MedicalDamageOutcome,
    apply_anatomical_damage_with_params,
};
use crate::zones::{BodyZone, PlayerMedicalState};

/// Future body-armor plate or helmet zone specification (GOST / NIJ class `1..6`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArmorZonePlate {
    /// Bitmask indexed by `1 << BodyZone::wire_index()`.
    pub zone_mask: u8,
    pub armor_class: u8,
    pub durability: f32,
    pub max_durability: f32,
    /// Fraction of stopped flesh damage transmitted as blunt trauma (`0.08..0.28`).
    pub blunt_throughput: f32,
}

impl ArmorZonePlate {
    pub fn covers(&self, zone: BodyZone) -> bool {
        (self.zone_mask & (1u8 << zone.wire_index())) != 0
    }

    pub fn effective_stop_threshold(&self) -> f32 {
        if self.durability <= 0.0 || self.max_durability <= 0.0 {
            return 0.0;
        }
        let dur_ratio = (self.durability / self.max_durability).clamp(0.0, 1.0);
        f32::from(self.armor_class) * 10.0 * (0.45 + 0.55 * dur_ratio)
    }
}

/// Complete future wearable armor loadout (hidden in 3D medical inspection, evaluated on hit).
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

impl ArmorLoadout {
    /// Returns `true` if any intact (`durability > 0`) armor plate or helmet covers `(zone, surface_side)`.
    pub fn covers_surface(&self, zone: BodyZone, surface_side: u8) -> bool {
        if zone == BodyZone::Head {
            return self
                .helmet
                .as_ref()
                .is_some_and(|p| p.covers(zone) && p.durability > 0.0);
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

/// Surface interaction result distinguishing unarmored flesh from stopped/penetrated armor plates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArmorSurfaceResult {
    /// Struck an unarmored body region: full flesh impact, blood spray, and body blood trace.
    Unarmored,
    /// Struck an armor plate/helmet and was stopped: blunt trauma only, zero bleeding, zero blood trace.
    StoppedByArmor,
    /// Struck an armor plate/helmet and penetrated: metallic plate entry + attenuated flesh wound.
    PenetratedArmor,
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
}

/// Future firearm / ballistic impact descriptor passed into `resolve_armored_hit`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BallisticHitInput {
    pub zone: BodyZone,
    /// `0=Front (front_plate), 1=Back (back_plate), 2/3=Side (soft_aramid)`.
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
) -> Option<&mut ArmorZonePlate> {
    if zone == BodyZone::Head {
        return armor
            .helmet
            .as_mut()
            .filter(|p| p.covers(zone) && p.durability > 0.0);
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

/// Evaluates an incoming ballistic hit against wearable armor plates/helmets, mutating durability
/// and returning exact surface classification, exit-armor coverage, and effective wound parameters.
pub fn evaluate_armored_hit(armor: &mut ArmorLoadout, hit: BallisticHitInput) -> EvaluatedArmorHit {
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

    let mut result = if let Some(plate) = select_plate_mut(armor, hit.zone, hit.surface_side) {
        let stop_threshold = plate.effective_stop_threshold();
        let pen = if hit.pen_power.is_finite() {
            hit.pen_power.max(0.0)
        } else {
            0.0
        };
        let armor_dmg = if hit.armor_damage.is_finite() {
            hit.armor_damage.max(0.0)
        } else {
            0.0
        };
        plate.durability = (plate.durability - armor_dmg).max(0.0);

        if pen < stop_threshold {
            // Stopped by plate: blunt trauma only, guaranteed zero bleeding or blood trace.
            let blunt = (raw_dmg * plate.blunt_throughput.clamp(0.05, 0.35)).max(0.0);
            EvaluatedArmorHit {
                surface: ArmorSurfaceResult::StoppedByArmor,
                exit_armored: true,
                effective_damage: blunt,
                effective_cause: DamageCause::BluntImpact,
                effective_caliber_mm: 0.0,
                bleed_chance: 0.0,
                fracture_chance: 0.0,
            }
        } else {
            // Penetrated plate: slightly attenuated flesh damage with real ammo wound chances.
            let atten = (1.0 - 0.15 * (stop_threshold / pen.max(1.0))).clamp(0.70, 1.0);
            EvaluatedArmorHit {
                surface: ArmorSurfaceResult::PenetratedArmor,
                exit_armored: false,
                effective_damage: raw_dmg * atten,
                effective_cause: hit.cause,
                effective_caliber_mm: hit.caliber_mm,
                bleed_chance: raw_bleed,
                fracture_chance: raw_frac,
            }
        }
    } else {
        EvaluatedArmorHit {
            surface: ArmorSurfaceResult::Unarmored,
            exit_armored: false,
            effective_damage: raw_dmg,
            effective_cause: hit.cause,
            effective_caliber_mm: hit.caliber_mm,
            bleed_chance: raw_bleed,
            fracture_chance: raw_frac,
        }
    };

    if result.surface != ArmorSurfaceResult::StoppedByArmor {
        result.exit_armored =
            armor.covers_surface(hit.zone, opposite_surface_side(hit.surface_side));
    }
    result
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
        rng_unit: if eval.surface == ArmorSurfaceResult::StoppedByArmor {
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
