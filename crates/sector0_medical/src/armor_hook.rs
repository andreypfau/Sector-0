use crate::damage::{
    AnatomicalHit, DamageCause, MedicalDamageOutcome, apply_anatomical_damage,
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
        return armor.helmet.as_mut().filter(|p| p.covers(zone));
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

/// Evaluates an incoming ballistic hit against wearable armor plates/helmets and routes
/// penetrated or blunt-throughput damage into `PlayerMedicalState`.
pub fn resolve_armored_hit(
    state: &mut PlayerMedicalState,
    armor: &mut ArmorLoadout,
    hit: BallisticHitInput,
    rng_unit: f32,
) -> MedicalDamageOutcome {
    let anat = AnatomicalHit {
        zone: hit.zone,
        surface_side: hit.surface_side,
        surface_u: hit.surface_u,
        surface_v: hit.surface_v,
    };

    if let Some(plate) = select_plate_mut(armor, hit.zone, hit.surface_side) {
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
            // Stopped by plate: convert to blunt trauma without bleeding or shrapnel.
            let blunt = (hit.flesh_damage * plate.blunt_throughput.clamp(0.05, 0.35)).max(0.0);
            return apply_anatomical_damage(
                state,
                anat,
                blunt,
                DamageCause::BluntImpact,
                0.0,
                0.0,
                0.0,
                0.99, // suppress light bleed roll on clean armor blunt stop
            );
        }

        // Penetrated plate: slightly attenuated flesh damage.
        let atten = (1.0 - 0.15 * (stop_threshold / pen.max(1.0))).clamp(0.70, 1.0);
        return apply_anatomical_damage(
            state,
            anat,
            hit.flesh_damage * atten,
            hit.cause,
            hit.caliber_mm,
            0.0,
            0.0,
            rng_unit,
        );
    }

    apply_anatomical_damage(
        state,
        anat,
        hit.flesh_damage,
        hit.cause,
        hit.caliber_mm,
        0.0,
        0.0,
        rng_unit,
    )
}
