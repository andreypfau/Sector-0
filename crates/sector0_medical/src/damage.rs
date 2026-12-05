use crate::zones::{BodyZone, DismembermentKind, LifeState, PlayerMedicalState};

pub const DEFAULT_BLEEDOUT_S: f32 = 20.0;
pub const OVERKILL_INSTANT_DEATH: f32 = 2.5;
pub const OVERKILL_EXPLOSIVE_SCATTER: f32 = 3.0;
pub const OVERKILL_ZONE_DESTROYED: f32 = 4.0;

const BLEED_DPS: f32 = 2.0;
const BLEED_TRIGGER_FRAC: f32 = 0.5;
const DOWNED_FINISH_DAMAGE: f32 = 20.0;

/// Result of applying a single damage event to a player body zone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MedicalDamageOutcome {
    pub life_state: LifeState,
    pub ragdoll: Option<DismembermentKind>,
    pub spawn_blood_pool: bool,
}

fn classify_dismemberment(
    zone: BodyZone,
    overkill_ratio: f32,
    is_explosive: bool,
) -> DismembermentKind {
    if is_explosive && overkill_ratio >= OVERKILL_EXPLOSIVE_SCATTER {
        DismembermentKind::FullBlastScatter
    } else if overkill_ratio >= OVERKILL_ZONE_DESTROYED {
        DismembermentKind::ZoneDestroyed(zone)
    } else {
        DismembermentKind::IntactRagdoll
    }
}

fn propagate_overflow(state: &mut PlayerMedicalState, source_zone: BodyZone, excess: f32) {
    if !excess.is_finite() || excess <= 0.0 {
        return;
    }
    let total_other_hp: f32 = state
        .zones
        .iter()
        .filter(|z| z.zone != source_zone && z.hp > 0.0)
        .map(|z| z.hp)
        .sum();
    if total_other_hp <= 0.0 {
        return;
    }
    for z in &mut state.zones {
        if z.zone != source_zone && z.hp > 0.0 {
            let share = excess * (z.hp / total_other_hp);
            z.hp = (z.hp - share).max(0.0);
        }
    }
}

fn apply_hit_trauma(
    state: &mut PlayerMedicalState,
    zone: BodyZone,
    damage: f32,
    is_explosive: bool,
) {
    let z = state.zone_mut(zone);
    let prev_hp = z.hp;
    z.hp = (prev_hp - damage).max(0.0);

    if z.hp == 0.0 || damage >= z.max_hp * BLEED_TRIGGER_FRAC || (is_explosive && damage >= 15.0) {
        z.bleeding = true;
    }
    if (zone.is_limb() && (z.hp == 0.0 || damage >= z.max_hp * BLEED_TRIGGER_FRAC))
        || (is_explosive && damage >= z.max_hp * 0.75)
    {
        z.fractured = true;
    }

    let excess = (damage - prev_hp).max(0.0);
    if excess > 0.0 {
        propagate_overflow(state, zone, excess);
    }
}

fn vital_zones_depleted(state: &PlayerMedicalState) -> bool {
    state.zone(BodyZone::Head).hp <= 0.0
        || state.zone(BodyZone::Thorax).hp <= 0.0
        || state.total_hp() <= 0.0
}

/// Applies ballistic or explosive damage to a body zone and updates life/ragdoll state.
pub fn apply_zone_damage(
    state: &mut PlayerMedicalState,
    zone: BodyZone,
    damage: f32,
    is_explosive: bool,
) -> MedicalDamageOutcome {
    if !damage.is_finite() || damage <= 0.0 || state.life_state == LifeState::Dead {
        return MedicalDamageOutcome {
            life_state: state.life_state,
            ragdoll: None,
            spawn_blood_pool: false,
        };
    }

    let current_hp = state.zone(zone).hp.max(0.0);
    // Floor denominator at 1.0 HP so blacked-out (0.0 HP) zones never divide by zero or yield NaN.
    let overkill_ratio = damage / current_hp.max(1.0);
    let downed_bleedout = match state.life_state {
        LifeState::Downed { bleedout_s } => Some(bleedout_s),
        LifeState::Alive | LifeState::Dead => None,
    };

    apply_hit_trauma(state, zone, damage, is_explosive);

    if let Some(bleedout_s) = downed_bleedout {
        let lethal_followup = zone.is_vital()
            || state.zone(zone).hp <= 0.0
            || overkill_ratio >= OVERKILL_INSTANT_DEATH
            || damage >= DOWNED_FINISH_DAMAGE
            || state.total_hp() <= 0.0;

        if lethal_followup {
            let kind = classify_dismemberment(zone, overkill_ratio, is_explosive);
            state.life_state = LifeState::Dead;
            state.recompute_modifiers();
            return MedicalDamageOutcome {
                life_state: LifeState::Dead,
                ragdoll: Some(kind),
                spawn_blood_pool: true,
            };
        }

        let remaining = (bleedout_s - damage * 0.25).max(0.0);
        if remaining <= 0.0 {
            state.life_state = LifeState::Dead;
            state.recompute_modifiers();
            return MedicalDamageOutcome {
                life_state: LifeState::Dead,
                ragdoll: Some(DismembermentKind::IntactRagdoll),
                spawn_blood_pool: true,
            };
        }

        state.life_state = LifeState::Downed {
            bleedout_s: remaining,
        };
        state.recompute_modifiers();
        return MedicalDamageOutcome {
            life_state: state.life_state,
            ragdoll: None,
            spawn_blood_pool: false,
        };
    }

    let vital_depleted = vital_zones_depleted(state);
    let massive_trauma = damage >= state.zone(zone).max_hp * OVERKILL_INSTANT_DEATH;

    if vital_depleted || massive_trauma {
        if overkill_ratio >= OVERKILL_INSTANT_DEATH {
            let kind = classify_dismemberment(zone, overkill_ratio, is_explosive);
            state.life_state = LifeState::Dead;
            state.recompute_modifiers();
            return MedicalDamageOutcome {
                life_state: LifeState::Dead,
                ragdoll: Some(kind),
                spawn_blood_pool: true,
            };
        }

        state.life_state = LifeState::Downed {
            bleedout_s: DEFAULT_BLEEDOUT_S,
        };
        state.recompute_modifiers();
        return MedicalDamageOutcome {
            life_state: state.life_state,
            ragdoll: None,
            spawn_blood_pool: false,
        };
    }

    state.recompute_modifiers();
    MedicalDamageOutcome {
        life_state: LifeState::Alive,
        ragdoll: None,
        spawn_blood_pool: false,
    }
}

/// Advances active bleeding and downed bleedout timers by `dt` seconds.
pub fn step_medical(state: &mut PlayerMedicalState, dt: f32) -> Option<DismembermentKind> {
    if !dt.is_finite() || dt <= 0.0 {
        return None;
    }

    match state.life_state {
        LifeState::Dead => None,
        LifeState::Downed { bleedout_s } => {
            let remaining = (bleedout_s - dt).max(0.0);
            if remaining <= 0.0 {
                state.life_state = LifeState::Dead;
                state.recompute_modifiers();
                Some(DismembermentKind::IntactRagdoll)
            } else {
                state.life_state = LifeState::Downed {
                    bleedout_s: remaining,
                };
                None
            }
        }
        LifeState::Alive => {
            let drain_per_zone = BLEED_DPS * dt;
            for zone in BodyZone::ALL {
                if state.zone(zone).bleeding {
                    let prev_hp = state.zone(zone).hp;
                    state.zone_mut(zone).hp = (prev_hp - drain_per_zone).max(0.0);
                    let excess = (drain_per_zone - prev_hp).max(0.0);
                    if excess > 0.0 {
                        propagate_overflow(state, zone, excess);
                    }
                }
            }

            if vital_zones_depleted(state) {
                state.life_state = LifeState::Downed {
                    bleedout_s: DEFAULT_BLEEDOUT_S,
                };
            }
            state.recompute_modifiers();
            None
        }
    }
}
