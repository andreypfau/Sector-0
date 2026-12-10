use crate::zones::{
    BodyZone, DismembermentKind, LifeState, PlayerMedicalState, WoundInstance, WoundKind,
};

pub const DEFAULT_BLEEDOUT_S: f32 = 60.0;
pub const OVERKILL_INSTANT_DEATH: f32 = 2.5;
pub const OVERKILL_EXPLOSIVE_SCATTER: f32 = 3.0;
pub const OVERKILL_ZONE_DESTROYED: f32 = 5.0;
pub const DISMEMBER_CALIBER_MM: f32 = 30.0;
pub const DISMEMBER_OVERPRESSURE_KPA: f32 = 600.0;
pub const DISMEMBER_BLAST_DIST_M: f32 = 3.5;

const LIGHT_BLEED_BASE_DPS: f32 = 0.65;
const HEAVY_BLEED_BASE_DPS: f32 = 2.20;
const BLEED_TRIGGER_FRAC: f32 = 0.5;
const DOWNED_FINISH_DAMAGE: f32 = 20.0;
const SPRINT_TRAUMA_INTERVAL_S: f32 = 0.75;

/// Physical cause of a damage event driving wound generation and dismemberment rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DamageCause {
    Shrapnel,
    Ballistic,
    Blast,
    Backblast,
    Fire,
    BluntImpact,
    TrackCrush,
    VehicleInterior,
    Fall,
}

/// Exact anatomical hit location on a humanoid body for 3D wound placement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnatomicalHit {
    pub zone: BodyZone,
    /// `0=Front, 1=Back, 2=Outer, 3=Inner`.
    pub surface_side: u8,
    pub surface_u: f32,
    pub surface_v: f32,
}

impl AnatomicalHit {
    pub const fn default_for(zone: BodyZone) -> Self {
        Self {
            zone,
            surface_side: 0,
            surface_u: 0.5,
            surface_v: 0.5,
        }
    }
}

/// Optional per-round ballistic wound probabilities and deterministic roll (`0.0..1.0`).
/// Used by small-arms rounds (e.g. 5.45 SP vs BS) and armor-stopped blunt trauma (`bleed_chance = 0.0`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BallisticWoundParams {
    pub bleed_chance: f32,
    pub fracture_chance: f32,
    pub rng_unit: f32,
}

/// Result of applying a single damage event to a player or NPC body zone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MedicalDamageOutcome {
    pub life_state: LifeState,
    pub ragdoll: Option<DismembermentKind>,
    pub spawn_blood_pool: bool,
}

/// Resolves world hit coordinates into an anatomical body zone (including Left/Right limb split)
/// and normalized surface coordinates `(surface_side, u, v)` for 3D wound rendering.
///
/// Coordinate convention (`AGENTS.md`): `yaw_rad = 0` faces `-Z`, right is `+X`, up is `+Y`.
pub fn resolve_anatomical_hit(
    foot_pos: [f64; 3],
    yaw_rad: f32,
    hit_pos: [f64; 3],
    incoming_dir: [f32; 3],
) -> AnatomicalHit {
    if !foot_pos.iter().all(|v| v.is_finite())
        || !hit_pos.iter().all(|v| v.is_finite())
        || !yaw_rad.is_finite()
    {
        return AnatomicalHit::default_for(BodyZone::Thorax);
    }

    let dx = (hit_pos[0] - foot_pos[0]) as f32;
    let local_y = (hit_pos[1] - foot_pos[1]) as f32;
    let dz = (hit_pos[2] - foot_pos[2]) as f32;

    // Facing -Z at yaw=0: forward = (-sin(yaw), 0, -cos(yaw)), right = (cos(yaw), 0, -sin(yaw)).
    let (sin_y, cos_y) = yaw_rad.sin_cos();
    let local_x = dx * cos_y - dz * sin_y;
    let local_fwd = -dx * sin_y - dz * cos_y;

    let (zone, seg_min_y, seg_max_y, seg_center_x, seg_half_w): (BodyZone, f32, f32, f32, f32) =
        if local_y >= 1.42 {
            (BodyZone::Head, 1.42, 1.88, 0.0, 0.24)
        } else if local_y >= 1.00 {
            if local_x <= -0.21 {
                (BodyZone::LeftArm, 0.72, 1.42, -0.34, 0.14)
            } else if local_x >= 0.21 {
                (BodyZone::RightArm, 0.72, 1.42, 0.34, 0.14)
            } else {
                (BodyZone::Thorax, 1.00, 1.42, 0.0, 0.22)
            }
        } else if local_y >= 0.72 {
            if local_x <= -0.22 {
                (BodyZone::LeftArm, 0.72, 1.42, -0.34, 0.14)
            } else if local_x >= 0.22 {
                (BodyZone::RightArm, 0.72, 1.42, 0.34, 0.14)
            } else {
                (BodyZone::Stomach, 0.72, 1.00, 0.0, 0.22)
            }
        } else if local_x < 0.0 {
            (BodyZone::LeftLeg, 0.0, 0.72, -0.13, 0.14)
        } else {
            (BodyZone::RightLeg, 0.0, 0.72, 0.13, 0.14)
        };

    let (dir_x, dir_fwd) = if incoming_dir.iter().all(|v| v.is_finite()) {
        (
            incoming_dir[0] * cos_y - incoming_dir[2] * sin_y,
            -incoming_dir[0] * sin_y - incoming_dir[2] * cos_y,
        )
    } else {
        (0.0, -1.0)
    };

    // Incoming vector points along projectile motion: coming toward player's front has dir_fwd < 0.
    let surface_side = if dir_fwd.abs() >= dir_x.abs() {
        if dir_fwd <= 0.0 { 0 } else { 1 }
    } else {
        let is_left_limb = matches!(zone, BodyZone::LeftArm | BodyZone::LeftLeg);
        let hit_from_right = dir_x < 0.0;
        if (is_left_limb && !hit_from_right) || (!is_left_limb && hit_from_right) {
            2 // Outer
        } else {
            3 // Inner
        }
    };

    let span_y = (seg_max_y - seg_min_y).max(0.1);
    let surface_v = ((local_y - seg_min_y) / span_y).clamp(0.15, 0.85);
    let u_raw = if surface_side <= 1 {
        0.5 + ((local_x - seg_center_x) / (seg_half_w * 2.0))
    } else {
        0.5 + (local_fwd / 0.30)
    };
    let surface_u = u_raw.clamp(0.15, 0.85);

    AnatomicalHit {
        zone,
        surface_side,
        surface_u,
        surface_v,
    }
}

/// Unified strict massive-trauma dismemberment threshold shared by both Players and `RagdollNpc`
/// (including `KnockedDown`, `Downed`, and post-mortem `Dead` corpses).
pub fn classify_unified_dismemberment(
    zone: BodyZone,
    overkill_ratio: f32,
    cause: DamageCause,
    caliber_mm: f32,
    overpressure_kpa: f32,
    blast_dist_m: f32,
) -> DismembermentKind {
    let ok = if overkill_ratio.is_finite() {
        overkill_ratio
    } else {
        0.0
    };
    let cal = if caliber_mm.is_finite() {
        caliber_mm
    } else {
        0.0
    };
    let op = if overpressure_kpa.is_finite() {
        overpressure_kpa
    } else {
        0.0
    };
    let dist = if blast_dist_m.is_finite() {
        blast_dist_m
    } else {
        f32::INFINITY
    };

    if cause == DamageCause::TrackCrush {
        return DismembermentKind::Crushed;
    }
    if (cause == DamageCause::Blast
        && op >= DISMEMBER_OVERPRESSURE_KPA
        && dist <= DISMEMBER_BLAST_DIST_M)
        || (cause == DamageCause::VehicleInterior && ok >= OVERKILL_EXPLOSIVE_SCATTER)
    {
        return DismembermentKind::FullBlastScatter;
    }
    if cal >= DISMEMBER_CALIBER_MM || ok >= OVERKILL_ZONE_DESTROYED {
        return DismembermentKind::ZoneDestroyed(zone);
    }
    DismembermentKind::IntactRagdoll
}

pub(crate) fn propagate_overflow(
    state: &mut PlayerMedicalState,
    source_zone: BodyZone,
    raw_excess: f32,
) {
    if !raw_excess.is_finite() || raw_excess <= 0.0 {
        return;
    }
    let excess = raw_excess * source_zone.blackout_overflow_mult();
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

fn push_wound(
    state: &mut PlayerMedicalState,
    hit: AnatomicalHit,
    kind: WoundKind,
    severity_01: f32,
) {
    let id = state.alloc_wound_id();
    state.zone_mut(hit.zone).add_wound(WoundInstance {
        wound_id: id,
        kind,
        severity_01: severity_01.clamp(0.15, 1.0),
        surface_side: hit.surface_side,
        surface_u: hit.surface_u,
        surface_v: hit.surface_v,
    });
}

fn generate_cause_wounds(
    state: &mut PlayerMedicalState,
    hit: AnatomicalHit,
    damage: f32,
    cause: DamageCause,
    caliber_mm: f32,
    rng_unit: f32,
    wound_params: Option<BallisticWoundParams>,
) {
    let raw_r = wound_params.map_or(rng_unit, |wp| wp.rng_unit);
    let r = if raw_r.is_finite() {
        raw_r.clamp(0.0, 0.9999)
    } else {
        0.5
    };
    let r2 = (r * 0.754_877_7 + 0.31).fract();
    let z_max = state.zone(hit.zone).max_hp.max(1.0);
    let z_hp_after = state.zone(hit.zone).hp;
    let sev = (damage / z_max).clamp(0.25, 1.0);

    match cause {
        DamageCause::Shrapnel => {
            if damage >= 20.0 && r < 0.48 {
                push_wound(state, hit, WoundKind::HeavyBleed, sev);
            } else if damage >= 3.5 || z_hp_after <= 0.0 {
                push_wound(state, hit, WoundKind::LightBleed, sev);
            }
            if z_hp_after <= 0.0 || (damage >= 6.0 && r < 0.72) {
                push_wound(state, hit, WoundKind::LodgedShrapnel, sev);
            }
            if hit.zone.is_limb() && (z_hp_after <= 0.0 || (damage >= 24.0 && r < 0.35)) {
                push_wound(state, hit, WoundKind::Fracture, sev);
            }
        }
        DamageCause::Ballistic => {
            if let Some(wp) = wound_params {
                let bleed_p = if wp.bleed_chance.is_finite() {
                    wp.bleed_chance.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let frac_p = if wp.fracture_chance.is_finite() {
                    wp.fracture_chance.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                if bleed_p > 0.0 {
                    if (damage >= 28.0 && r < bleed_p * 0.55)
                        || (z_hp_after <= 0.0 && r < bleed_p.max(0.45))
                    {
                        push_wound(state, hit, WoundKind::HeavyBleed, sev);
                    } else if r < bleed_p || (z_hp_after <= 0.0 && bleed_p >= 0.15) {
                        push_wound(state, hit, WoundKind::LightBleed, sev);
                    }
                }
                if hit.zone.is_limb()
                    && frac_p > 0.0
                    && (r2 < frac_p || (z_hp_after <= 0.0 && frac_p >= 0.10))
                {
                    push_wound(state, hit, WoundKind::Fracture, sev);
                }
            } else if caliber_mm >= 12.0 {
                if r < 0.75 || z_hp_after <= 0.0 {
                    push_wound(state, hit, WoundKind::HeavyBleed, sev);
                } else {
                    push_wound(state, hit, WoundKind::LightBleed, sev);
                }
                if hit.zone.is_limb() && (z_hp_after <= 0.0 || r < 0.60) {
                    push_wound(state, hit, WoundKind::Fracture, sev);
                }
            } else {
                if r < 0.30 && damage >= 18.0 {
                    push_wound(state, hit, WoundKind::HeavyBleed, sev);
                } else if damage >= 8.0 || z_hp_after <= 0.0 {
                    push_wound(state, hit, WoundKind::LightBleed, sev);
                }
                if hit.zone.is_limb() && (z_hp_after <= 0.0 || damage >= z_max * BLEED_TRIGGER_FRAC)
                {
                    push_wound(state, hit, WoundKind::Fracture, sev);
                }
            }
        }
        DamageCause::Blast => {
            if damage >= 26.0 || z_hp_after <= 0.0 {
                push_wound(state, hit, WoundKind::HeavyBleed, sev);
            } else if damage >= 10.0 {
                push_wound(state, hit, WoundKind::LightBleed, sev);
            }
            if hit.zone.is_limb() && (z_hp_after <= 0.0 || damage >= z_max * 0.45) {
                push_wound(state, hit, WoundKind::Fracture, sev);
            }
        }
        DamageCause::Backblast => {
            push_wound(state, hit, WoundKind::Burn, sev.clamp(0.4, 1.0));
            if r < 0.35 || z_hp_after <= 0.0 {
                push_wound(state, hit, WoundKind::LightBleed, sev);
            }
        }
        DamageCause::Fire => {
            push_wound(state, hit, WoundKind::Burn, (damage / 30.0).clamp(0.2, 1.0));
        }
        DamageCause::BluntImpact | DamageCause::TrackCrush => {
            if let Some(wp) = wound_params {
                let bleed_p = if wp.bleed_chance.is_finite() {
                    wp.bleed_chance.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let frac_p = if wp.fracture_chance.is_finite() {
                    wp.fracture_chance.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                if hit.zone.is_limb() && frac_p > 0.0 && r2 < frac_p {
                    push_wound(state, hit, WoundKind::Fracture, sev);
                }
                if bleed_p > 0.0 && damage >= 20.0 && r < bleed_p {
                    push_wound(state, hit, WoundKind::LightBleed, sev);
                }
            } else {
                if hit.zone.is_limb() && (z_hp_after <= 0.0 || (damage >= 15.0 && r < 0.65)) {
                    push_wound(state, hit, WoundKind::Fracture, sev);
                }
                if damage >= 20.0 && r < 0.25 {
                    push_wound(state, hit, WoundKind::LightBleed, sev);
                }
            }
        }
        DamageCause::VehicleInterior => {
            push_wound(state, hit, WoundKind::Burn, sev);
            push_wound(state, hit, WoundKind::HeavyBleed, sev);
            if r < 0.55 {
                push_wound(state, hit, WoundKind::LodgedShrapnel, sev);
            }
        }
        DamageCause::Fall => {
            if hit.zone.is_leg() && (z_hp_after <= 0.0 || damage >= 18.0) {
                push_wound(state, hit, WoundKind::Fracture, sev);
            }
            if damage >= 35.0 {
                push_wound(state, hit, WoundKind::LightBleed, sev);
            }
        }
    }
}

pub(crate) fn vital_zones_depleted(state: &PlayerMedicalState) -> bool {
    state.zone(BodyZone::Head).hp <= 0.0
        || state.zone(BodyZone::Thorax).hp <= 0.0
        || state.total_hp() <= 0.0
}

/// Evaluates an `Alive -> Downed` knockout transition and records the triggering zone(s) in
/// `prior_knockout_zones_mask`. Returns `true` (fatal -> `Dead`) if any newly knocked-out zone
/// ALREADY caused a knockout earlier in this life before revival.
pub(crate) fn enter_downed_or_repeat_death(
    state: &mut PlayerMedicalState,
    trigger_zone: Option<BodyZone>,
) -> bool {
    let mut ko_mask = 0u8;
    if state.zone(BodyZone::Head).hp <= 0.0 {
        ko_mask |= BodyZone::Head.bit();
    }
    if state.zone(BodyZone::Thorax).hp <= 0.0 {
        ko_mask |= BodyZone::Thorax.bit();
    }
    if ko_mask == 0
        && let Some(z) = trigger_zone
    {
        ko_mask |= z.bit();
    }
    if ko_mask != 0 && (state.prior_knockout_zones_mask & ko_mask) != 0 {
        state.life_state = LifeState::Dead;
        return true;
    }
    state.prior_knockout_zones_mask |= ko_mask;
    state.life_state = LifeState::Downed {
        bleedout_s: DEFAULT_BLEEDOUT_S,
    };
    false
}

/// Applies typed anatomical damage to a player or NPC (including post-mortem dismemberment check).
#[allow(clippy::too_many_arguments)]
pub fn apply_anatomical_damage(
    state: &mut PlayerMedicalState,
    hit: AnatomicalHit,
    damage: f32,
    cause: DamageCause,
    caliber_mm: f32,
    overpressure_kpa: f32,
    blast_dist_m: f32,
    rng_unit: f32,
) -> MedicalDamageOutcome {
    apply_anatomical_damage_with_params(
        state,
        hit,
        damage,
        cause,
        caliber_mm,
        overpressure_kpa,
        blast_dist_m,
        rng_unit,
        None,
    )
}

/// Applies typed anatomical damage with optional explicit per-round ballistic wound probabilities.
#[allow(clippy::too_many_arguments)]
pub fn apply_anatomical_damage_with_params(
    state: &mut PlayerMedicalState,
    hit: AnatomicalHit,
    damage: f32,
    cause: DamageCause,
    caliber_mm: f32,
    overpressure_kpa: f32,
    blast_dist_m: f32,
    rng_unit: f32,
    wound_params: Option<BallisticWoundParams>,
) -> MedicalDamageOutcome {
    if !damage.is_finite() || damage <= 0.0 {
        return MedicalDamageOutcome {
            life_state: state.life_state,
            ragdoll: None,
            spawn_blood_pool: false,
        };
    }

    // Already-Dead body can still suffer post-mortem dismemberment under extreme trauma!
    if state.life_state == LifeState::Dead {
        let base_hp = state.zone(hit.zone).base_max_hp.max(1.0);
        let pm_overkill = damage / base_hp;
        let kind = classify_unified_dismemberment(
            hit.zone,
            pm_overkill,
            cause,
            caliber_mm,
            overpressure_kpa,
            blast_dist_m,
        );
        let escalated = kind != DismembermentKind::IntactRagdoll;
        return MedicalDamageOutcome {
            life_state: LifeState::Dead,
            ragdoll: escalated.then_some(kind),
            spawn_blood_pool: escalated,
        };
    }

    let base_max_hp = state.zone(hit.zone).base_max_hp.max(1.0);
    let overkill_ratio = damage / base_max_hp;
    let downed_bleedout = match state.life_state {
        LifeState::Downed { bleedout_s } => Some(bleedout_s),
        LifeState::Alive | LifeState::Dead => None,
    };

    // Apply HP loss & overflow.
    let prev_hp = state.zone(hit.zone).hp;
    state.zone_mut(hit.zone).hp = (prev_hp - damage).max(0.0);
    generate_cause_wounds(
        state,
        hit,
        damage,
        cause,
        caliber_mm,
        rng_unit,
        wound_params,
    );
    let excess = (damage - prev_hp).max(0.0);
    if excess > 0.0 {
        propagate_overflow(state, hit.zone, excess);
    }

    // Hit pain shock spike (decays over 4–7s in metabolism step).
    let shock = (damage / 55.0).clamp(0.18, 0.80);
    state.pain_shock_01 = state.pain_shock_01.max(shock);

    if let Some(bleedout_s) = downed_bleedout {
        let lethal_followup = hit.zone.is_vital()
            || state.zone(hit.zone).hp <= 0.0
            || overkill_ratio >= OVERKILL_INSTANT_DEATH
            || damage >= DOWNED_FINISH_DAMAGE
            || cause == DamageCause::TrackCrush
            || state.total_hp() <= 0.0;

        if lethal_followup {
            let kind = classify_unified_dismemberment(
                hit.zone,
                overkill_ratio,
                cause,
                caliber_mm,
                overpressure_kpa,
                blast_dist_m,
            );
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
        crate::metabolism::recompute_pain(state);
        state.recompute_modifiers();
        return MedicalDamageOutcome {
            life_state: state.life_state,
            ragdoll: None,
            spawn_blood_pool: false,
        };
    }

    let vital_depleted = vital_zones_depleted(state);
    let massive_trauma = damage >= state.zone(hit.zone).max_hp * OVERKILL_INSTANT_DEATH
        || cause == DamageCause::TrackCrush;

    if vital_depleted || massive_trauma {
        let instant_death = overkill_ratio >= OVERKILL_INSTANT_DEATH
            || (hit.zone == BodyZone::Head && caliber_mm >= DISMEMBER_CALIBER_MM)
            || cause == DamageCause::TrackCrush
            || (cause == DamageCause::Blast
                && overpressure_kpa >= DISMEMBER_OVERPRESSURE_KPA
                && blast_dist_m <= DISMEMBER_BLAST_DIST_M);
        if instant_death || enter_downed_or_repeat_death(state, Some(hit.zone)) {
            let kind = classify_unified_dismemberment(
                hit.zone,
                overkill_ratio,
                cause,
                caliber_mm,
                overpressure_kpa,
                blast_dist_m,
            );
            state.life_state = LifeState::Dead;
            state.recompute_modifiers();
            return MedicalDamageOutcome {
                life_state: LifeState::Dead,
                ragdoll: Some(kind),
                spawn_blood_pool: true,
            };
        }

        crate::metabolism::recompute_pain(state);
        state.recompute_modifiers();
        return MedicalDamageOutcome {
            life_state: state.life_state,
            ragdoll: None,
            spawn_blood_pool: false,
        };
    }

    crate::metabolism::recompute_pain(state);
    state.recompute_modifiers();
    MedicalDamageOutcome {
        life_state: LifeState::Alive,
        ragdoll: None,
        spawn_blood_pool: false,
    }
}

/// One anatomical zone share inside a simultaneous multi-zone event (blast / backblast).
#[derive(Debug, Clone, Copy)]
pub struct AnatomicalBatchHit {
    pub hit: AnatomicalHit,
    pub damage: f32,
    pub rng_unit: f32,
}

fn dismember_severity_rank(kind: DismembermentKind) -> u8 {
    match kind {
        DismembermentKind::IntactRagdoll => 0,
        DismembermentKind::ZoneDestroyed(_) => 1,
        DismembermentKind::Crushed => 2,
        DismembermentKind::FullBlastScatter => 3,
    }
}

/// Applies all zone shares of a single simultaneous explosion/backblast and evaluates
/// `Alive -> Downed -> Dead` transitions once after the whole batch, preventing the `Head`
/// share of the same blast from finishing off a target whose `Thorax` just went to `Downed`.
pub fn apply_anatomical_damage_batch(
    state: &mut PlayerMedicalState,
    hits: &[AnatomicalBatchHit],
    cause: DamageCause,
    caliber_mm: f32,
    overpressure_kpa: f32,
    blast_dist_m: f32,
) -> MedicalDamageOutcome {
    if !hits.iter().any(|e| e.damage.is_finite() && e.damage > 0.0) {
        return MedicalDamageOutcome {
            life_state: state.life_state,
            ragdoll: None,
            spawn_blood_pool: false,
        };
    }

    if state.life_state == LifeState::Dead {
        let mut worst = DismembermentKind::IntactRagdoll;
        for entry in hits {
            if !entry.damage.is_finite() || entry.damage <= 0.0 {
                continue;
            }
            let base_hp = state.zone(entry.hit.zone).base_max_hp.max(1.0);
            let kind = classify_unified_dismemberment(
                entry.hit.zone,
                entry.damage / base_hp,
                cause,
                caliber_mm,
                overpressure_kpa,
                blast_dist_m,
            );
            if dismember_severity_rank(kind) > dismember_severity_rank(worst) {
                worst = kind;
            }
        }
        let escalated = worst != DismembermentKind::IntactRagdoll;
        return MedicalDamageOutcome {
            life_state: LifeState::Dead,
            ragdoll: escalated.then_some(worst),
            spawn_blood_pool: escalated,
        };
    }

    let downed_bleedout = match state.life_state {
        LifeState::Downed { bleedout_s } => Some(bleedout_s),
        LifeState::Alive | LifeState::Dead => None,
    };

    let mut total_damage = 0.0_f32;
    let mut any_instant_death = false;
    let mut any_massive_trauma = false;
    let mut any_lethal_followup = false;
    let mut worst_kind = DismembermentKind::IntactRagdoll;

    for entry in hits {
        if !entry.damage.is_finite() || entry.damage <= 0.0 {
            continue;
        }
        let damage = entry.damage;
        let hit = entry.hit;
        total_damage += damage;
        let base_max_hp = state.zone(hit.zone).base_max_hp.max(1.0);
        let overkill_ratio = damage / base_max_hp;

        let prev_hp = state.zone(hit.zone).hp;
        state.zone_mut(hit.zone).hp = (prev_hp - damage).max(0.0);
        generate_cause_wounds(state, hit, damage, cause, caliber_mm, entry.rng_unit, None);
        let excess = (damage - prev_hp).max(0.0);
        if excess > 0.0 {
            propagate_overflow(state, hit.zone, excess);
        }

        let shock = (damage / 55.0).clamp(0.18, 0.80);
        state.pain_shock_01 = state.pain_shock_01.max(shock);

        let kind = classify_unified_dismemberment(
            hit.zone,
            overkill_ratio,
            cause,
            caliber_mm,
            overpressure_kpa,
            blast_dist_m,
        );
        if dismember_severity_rank(kind) > dismember_severity_rank(worst_kind) {
            worst_kind = kind;
        }

        if damage >= state.zone(hit.zone).max_hp * OVERKILL_INSTANT_DEATH
            || cause == DamageCause::TrackCrush
        {
            any_massive_trauma = true;
        }
        if overkill_ratio >= OVERKILL_INSTANT_DEATH
            || cause == DamageCause::TrackCrush
            || (cause == DamageCause::Blast
                && overpressure_kpa >= DISMEMBER_OVERPRESSURE_KPA
                && blast_dist_m <= DISMEMBER_BLAST_DIST_M)
        {
            any_instant_death = true;
        }
        if hit.zone.is_vital()
            || state.zone(hit.zone).hp <= 0.0
            || overkill_ratio >= OVERKILL_INSTANT_DEATH
            || cause == DamageCause::TrackCrush
        {
            any_lethal_followup = true;
        }
    }

    if let Some(bleedout_s) = downed_bleedout {
        if any_lethal_followup || total_damage >= DOWNED_FINISH_DAMAGE || state.total_hp() <= 0.0 {
            state.life_state = LifeState::Dead;
            state.recompute_modifiers();
            return MedicalDamageOutcome {
                life_state: LifeState::Dead,
                ragdoll: Some(worst_kind),
                spawn_blood_pool: true,
            };
        }
        let remaining = (bleedout_s - total_damage * 0.25).max(0.0);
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
        crate::metabolism::recompute_pain(state);
        state.recompute_modifiers();
        return MedicalDamageOutcome {
            life_state: state.life_state,
            ragdoll: None,
            spawn_blood_pool: false,
        };
    }

    let vital_depleted = vital_zones_depleted(state);
    let both_vitals_zeroed =
        state.zone(BodyZone::Head).hp <= 0.0 && state.zone(BodyZone::Thorax).hp <= 0.0;
    if vital_depleted || any_massive_trauma {
        if any_instant_death || both_vitals_zeroed || enter_downed_or_repeat_death(state, None) {
            state.life_state = LifeState::Dead;
            state.recompute_modifiers();
            return MedicalDamageOutcome {
                life_state: LifeState::Dead,
                ragdoll: Some(worst_kind),
                spawn_blood_pool: true,
            };
        }
        crate::metabolism::recompute_pain(state);
        state.recompute_modifiers();
        return MedicalDamageOutcome {
            life_state: state.life_state,
            ragdoll: None,
            spawn_blood_pool: false,
        };
    }

    crate::metabolism::recompute_pain(state);
    state.recompute_modifiers();
    MedicalDamageOutcome {
        life_state: LifeState::Alive,
        ragdoll: None,
        spawn_blood_pool: false,
    }
}

/// Backward-compatible wrapper preserving legacy callers during server migration.
pub fn apply_zone_damage(
    state: &mut PlayerMedicalState,
    zone: BodyZone,
    damage: f32,
    is_explosive: bool,
) -> MedicalDamageOutcome {
    let cause = if is_explosive {
        DamageCause::Blast
    } else {
        DamageCause::Ballistic
    };
    let (overpressure_kpa, blast_dist_m) = if is_explosive && damage >= 200.0 {
        (650.0, 2.0)
    } else {
        (0.0, 10.0)
    };
    apply_anatomical_damage(
        state,
        AnatomicalHit::default_for(zone),
        damage,
        cause,
        0.0,
        overpressure_kpa,
        blast_dist_m,
        0.5,
    )
}

/// Applies Tarkov-style damage (`2.5 HP` for 1 leg, `4.5 HP` for 2 legs every `0.75 s`)
/// when sprinting on `0 HP` blacked-out legs (even under painkillers!).
pub fn apply_blacked_leg_sprint_tick(state: &mut PlayerMedicalState, dt: f32) -> bool {
    if !dt.is_finite() || dt <= 0.0 || state.life_state != LifeState::Alive {
        return false;
    }
    let left_zero = state.zone(BodyZone::LeftLeg).hp <= 0.0;
    let right_zero = state.zone(BodyZone::RightLeg).hp <= 0.0;
    if !left_zero && !right_zero {
        state.sprint_trauma_accum_s = 0.0;
        return false;
    }
    state.sprint_trauma_accum_s += dt;
    if state.sprint_trauma_accum_s + 1e-5 < SPRINT_TRAUMA_INTERVAL_S {
        return false;
    }
    state.sprint_trauma_accum_s = (state.sprint_trauma_accum_s - SPRINT_TRAUMA_INTERVAL_S).max(0.0);
    let (source_zone, raw_dmg) = if left_zero && right_zero {
        (BodyZone::LeftLeg, 4.5)
    } else if left_zero {
        (BodyZone::LeftLeg, 2.5)
    } else {
        (BodyZone::RightLeg, 2.5)
    };
    propagate_overflow(state, source_zone, raw_dmg);
    state.pain_shock_01 = (state.pain_shock_01 + 0.18).min(1.0);
    if vital_zones_depleted(state) {
        let _ = enter_downed_or_repeat_death(state, Some(source_zone));
    }
    state.recompute_modifiers();
    true
}

/// Computes total per-second bleed HP drain for a single zone from its active wounds.
pub fn zone_bleed_dps(state: &PlayerMedicalState, zone: BodyZone) -> f32 {
    let mut dps = 0.0_f32;
    for w in state.zone(zone).iter_wounds() {
        match w.kind {
            WoundKind::LightBleed => {
                dps += LIGHT_BLEED_BASE_DPS * (0.7 + 0.6 * w.severity_01);
            }
            WoundKind::HeavyBleed => {
                dps += HEAVY_BLEED_BASE_DPS * (0.8 + 0.4 * w.severity_01);
            }
            WoundKind::Fracture | WoundKind::LodgedShrapnel | WoundKind::Burn => {}
        }
    }
    dps
}

/// Advances active bleeding and downed bleedout timers by `dt` seconds.
pub fn step_medical(state: &mut PlayerMedicalState, dt: f32) -> Option<DismembermentKind> {
    if !dt.is_finite() || dt <= 0.0 {
        return None;
    }

    match state.life_state {
        LifeState::Dead => None,
        LifeState::Downed { bleedout_s } => {
            let rate = if state.any_heavy_bleeding() {
                2.0
            } else if state.any_bleeding() {
                1.0
            } else {
                0.35
            };
            let remaining = (bleedout_s - dt * rate).max(0.0);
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
            for zone in BodyZone::ALL {
                let drain = zone_bleed_dps(state, zone) * dt;
                if drain > 0.0 {
                    let prev_hp = state.zone(zone).hp;
                    state.zone_mut(zone).hp = (prev_hp - drain).max(0.0);
                    let excess = (drain - prev_hp).max(0.0);
                    if excess > 0.0 {
                        propagate_overflow(state, zone, excess);
                    }
                }
            }

            if vital_zones_depleted(state) && enter_downed_or_repeat_death(state, None) {
                state.recompute_modifiers();
                return Some(DismembermentKind::IntactRagdoll);
            }
            state.recompute_modifiers();
            None
        }
    }
}
