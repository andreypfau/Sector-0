//! Bot tactical utility actions: parabolic frag/smoke grenade throws (with `0x8000_0000 | npc_id`),
//! real `PlayerMedicalState` self-treatment (tourniquet/bandage/painkiller/IFAK/splint),
//! CQB sidearm switching, and close-quarters stock bash.

use sector0_medical::{
    BlisterDrug, BodyZone, DRESS_BANDAGE, DRESS_SPLINT, DRESS_TAMPONADE, DRESS_TOURNIQUET,
    LifeState, LimpMode, PlayerMedicalState, WoundKind, apply_blister_pills, recompute_pain,
};

use crate::grenade_plugin::GRENADE_GRAVITY_MPS2;
use crate::vehicle_plugin::McrsWorldVoxelQuery;

use super::NpcWeaponPreset;

/// Bit 31 tag preventing NPC thrower/vocal IDs from colliding with local player network IDs.
pub const NPC_NET_ID_TAG: u32 = 0x8000_0000;

#[inline]
#[must_use]
pub const fn tagged_npc_net_id(npc_id: u32) -> u32 {
    NPC_NET_ID_TAG | npc_id
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NpcMedActionKind {
    Tourniquet,
    Bandage,
    Painkiller,
    Ifak,
    Splint,
}

impl NpcMedActionKind {
    #[must_use]
    pub const fn duration_s(self) -> f32 {
        match self {
            Self::Tourniquet => 3.5,
            Self::Bandage => 3.6,
            Self::Painkiller => 2.0,
            Self::Ifak => 4.0,
            Self::Splint => 4.2,
        }
    }

    #[must_use]
    pub const fn wire_med_kind(self) -> u8 {
        match self {
            Self::Tourniquet => sector0_protocol::messages::NPC_AI_EXT_MED_TOURNIQUET,
            Self::Painkiller => sector0_protocol::messages::NPC_AI_EXT_MED_PAINKILLER,
            Self::Bandage | Self::Ifak | Self::Splint => {
                sector0_protocol::messages::NPC_AI_EXT_MED_BANDAGE
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ActiveNpcMedAction {
    pub kind: NpcMedActionKind,
    pub zone: BodyZone,
    pub elapsed_s: f32,
    pub duration_s: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct ActiveNpcGrenadeThrow {
    pub is_smoke: bool,
    pub elapsed_s: f32,
    pub duration_s: f32,
    pub target_pos: glam::DVec3,
    pub launch_vel: glam::DVec3,
    pub released: bool,
}

#[derive(Debug, Clone)]
pub struct NpcUtilityState {
    pub bandages: u8,
    pub tourniquets: u8,
    pub painkillers: u8,
    pub ifaks: u8,
    pub splints: u8,
    pub frag_count: u8,
    pub smoke_count: u8,
    pub frag_id: String,
    pub smoke_id: String,
    pub sidearm_preset: Option<NpcWeaponPreset>,
    pub primary_preset: NpcWeaponPreset,
    pub using_sidearm: bool,
    pub active_med: Option<ActiveNpcMedAction>,
    pub active_throw: Option<ActiveNpcGrenadeThrow>,
    pub grenade_cooldown_s: f32,
    pub melee_cooldown_s: f32,
}

impl Default for NpcUtilityState {
    fn default() -> Self {
        Self {
            bandages: 0,
            tourniquets: 0,
            painkillers: 0,
            ifaks: 0,
            splints: 0,
            frag_count: 0,
            smoke_count: 0,
            frag_id: "f1_grenade".to_owned(),
            smoke_id: "rdg2_smoke_grenade".to_owned(),
            sidearm_preset: None,
            primary_preset: NpcWeaponPreset::None,
            using_sidearm: false,
            active_med: None,
            active_throw: None,
            grenade_cooldown_s: 0.0,
            melee_cooldown_s: 0.0,
        }
    }
}

const FRAG_MIN_RANGE_M: f64 = 8.0;
const FRAG_MIN_HORIZ_RANGE_M: f64 = 7.5;
const FRAG_MAX_RANGE_M: f64 = 28.0;
const SMOKE_MIN_RANGE_M: f64 = 4.0;
const SMOKE_MAX_RANGE_M: f64 = 24.0;
const FRAG_ALLY_SAFETY_RADIUS_M: f64 = 6.5;
const GRENADE_SOLVER_ANGLES_DEG: [f64; 4] = [16.0, 28.0, 42.0, 56.0];
const GRENADE_SOLVER_MIN_SPEED_MPS: f64 = 6.0;
const GRENADE_SOLVER_MAX_SPEED_MPS: f64 = 28.0;
const GRENADE_SOLVER_SEGMENTS: usize = 24;
const GRENADE_CLEARANCE_RADIUS_M: f64 = 0.24;
const NPC_IFAK_HEAL_BUDGET_HP: f32 = 90.0;
const CQB_SIDEARM_MAX_RANGE_M: f64 = 10.0;
const CQB_MELEE_MAX_RANGE_M: f64 = 2.0;

#[inline]
fn grenade_envelope_clear(q: &McrsWorldVoxelQuery<'_>, p: glam::DVec3) -> bool {
    let r = GRENADE_CLEARANCE_RADIUS_M;
    let probes = [
        p,
        p + glam::DVec3::new(r, 0.0, 0.0),
        p + glam::DVec3::new(-r, 0.0, 0.0),
        p + glam::DVec3::new(0.0, 0.0, r),
        p + glam::DVec3::new(0.0, 0.0, -r),
        p + glam::DVec3::new(0.0, r, 0.0),
        p + glam::DVec3::new(0.0, -0.14, 0.0),
    ];
    !probes.iter().any(|&pt| super::is_point_in_solid_block(q, pt))
}

/// Validates at actual throw-release time that the live hand origin and initial flight corridor
/// (`~0.42 s`, `>= 2.8 m`) are completely clear of walls, ceilings, door lintels, and teammates so
/// a bot that shifted during the throw wind-up never bounces a grenade onto its own feet.
#[must_use]
pub fn is_grenade_release_clear(
    q: Option<&McrsWorldVoxelQuery<'_>>,
    eye: glam::DVec3,
    hand_origin: glam::DVec3,
    launch_vel: glam::DVec3,
    is_smoke: bool,
    ally_positions: &[glam::DVec3],
) -> bool {
    if !eye.is_finite()
        || !hand_origin.is_finite()
        || !launch_vel.is_finite()
        || launch_vel.length_squared() < 1.0
    {
        return false;
    }
    if !is_smoke {
        let dir_xz = glam::DVec3::new(launch_vel.x, 0.0, launch_vel.z).normalize_or_zero();
        let horiz_speed = launch_vel.x.hypot(launch_vel.z).max(0.1);
        let g = f64::from(GRENADE_GRAVITY_MPS2);
        if dir_xz.length_squared() > 0.5 {
            for &ally in ally_positions {
                if !ally.is_finite() {
                    continue;
                }
                let rel_xz = glam::DVec3::new(ally.x - hand_origin.x, 0.0, ally.z - hand_origin.z);
                let along = rel_xz.dot(dir_xz);
                if (0.0..=3.2).contains(&along) {
                    let perp_sq = (rel_xz - dir_xz * along).length_squared();
                    if perp_sq <= 0.85 * 0.85 {
                        let t = along / horiz_speed;
                        let arc_y = hand_origin.y + launch_vel.y * t - 0.5 * g * t * t;
                        if arc_y >= ally.y - 0.15 && arc_y <= ally.y + 2.15 {
                            return false;
                        }
                    }
                }
            }
        }
    }
    let Some(q) = q else {
        return true;
    };
    if !super::has_voxel_los(Some(q), eye, hand_origin) || !grenade_envelope_clear(q, hand_origin) {
        return false;
    }
    let g = f64::from(GRENADE_GRAVITY_MPS2);
    let mut prev = hand_origin;
    for step in 1..=9 {
        let t = 0.05 * (step as f64);
        let curr = hand_origin + launch_vel * t + glam::DVec3::new(0.0, -0.5 * g * t * t, 0.0);
        if !super::has_voxel_los(Some(q), prev, curr) || !grenade_envelope_clear(q, curr) {
            return false;
        }
        prev = curr;
    }
    true
}

/// Solves a clear parabolic grenade launch velocity from `from` to `target` across
/// `[16°, 28°, 42°, 56°]` elevation angles (low indoor-friendly arc tried first) with 24-segment
/// 3D-envelope voxel clearance checks, minimum horizontal frag safety, and friendly-fire guards.
#[must_use]
pub fn solve_grenade_arc(
    q: Option<&McrsWorldVoxelQuery<'_>>,
    from: glam::DVec3,
    target: glam::DVec3,
    ally_positions: &[glam::DVec3],
    is_smoke: bool,
) -> Option<glam::DVec3> {
    if !from.is_finite() || !target.is_finite() {
        return None;
    }
    let delta = target - from;
    let dist = delta.length();
    if !dist.is_finite() {
        return None;
    }
    let (min_range, max_range) = if is_smoke {
        (SMOKE_MIN_RANGE_M, SMOKE_MAX_RANGE_M)
    } else {
        (FRAG_MIN_RANGE_M, FRAG_MAX_RANGE_M)
    };
    if !(min_range..=max_range).contains(&dist) {
        return None;
    }

    let horiz_dist = delta.x.hypot(delta.z);
    if !horiz_dist.is_finite() || horiz_dist < 0.5 {
        return None;
    }
    // Never lob a frag nearly vertically up/down a stairwell right onto ourselves.
    if !is_smoke && horiz_dist < FRAG_MIN_HORIZ_RANGE_M {
        return None;
    }

    if !is_smoke {
        let safety_sq = FRAG_ALLY_SAFETY_RADIUS_M * FRAG_ALLY_SAFETY_RADIUS_M;
        if ally_positions
            .iter()
            .any(|ally| ally.is_finite() && ally.distance_squared(target) <= safety_sq)
        {
            return None;
        }
    }

    let horiz_dir = glam::DVec3::new(delta.x / horiz_dist, 0.0, delta.z / horiz_dist);
    let g = f64::from(GRENADE_GRAVITY_MPS2);

    for deg in GRENADE_SOLVER_ANGLES_DEG {
        let (sin_a, cos_a) = deg.to_radians().sin_cos();
        let drop = horiz_dist * (sin_a / cos_a) - delta.y;
        if !drop.is_finite() || drop <= 0.05 {
            continue;
        }
        let v0_sq = (g * horiz_dist * horiz_dist) / (2.0 * cos_a * cos_a * drop);
        if !v0_sq.is_finite() || v0_sq <= 0.0 {
            continue;
        }
        let v0 = v0_sq.sqrt();
        // Reject speeds outside physical throw range instead of silently clamping and slamming ceilings.
        if !v0.is_finite() || !(GRENADE_SOLVER_MIN_SPEED_MPS..=GRENADE_SOLVER_MAX_SPEED_MPS).contains(&v0) {
            continue;
        }
        let launch_vel = horiz_dir * (v0 * cos_a) + glam::DVec3::Y * (v0 * sin_a);
        let flight_time = horiz_dist / (v0 * cos_a);
        if !flight_time.is_finite() || flight_time <= 0.0 {
            continue;
        }

        if let Some(q_ref) = q {
            if !grenade_envelope_clear(q_ref, from) {
                return None;
            }
            let mut prev = from;
            let mut clear = true;
            for step in 1..=GRENADE_SOLVER_SEGMENTS {
                let t = flight_time * (step as f64) / (GRENADE_SOLVER_SEGMENTS as f64);
                let curr = from + launch_vel * t + glam::DVec3::new(0.0, -0.5 * g * t * t, 0.0);
                // Keep full 3D envelope clearance up until final landing approach near target.
                let check_env = step < GRENADE_SOLVER_SEGMENTS && curr.distance_squared(target) > 1.2 * 1.2;
                if !super::has_voxel_los(Some(q_ref), prev, curr)
                    || (check_env && !grenade_envelope_clear(q_ref, curr))
                {
                    clear = false;
                    break;
                }
                prev = curr;
            }
            if !clear {
                continue;
            }
        }
        return Some(launch_vel);
    }

    None
}

fn make_med_action(kind: NpcMedActionKind, zone: BodyZone) -> ActiveNpcMedAction {
    ActiveNpcMedAction {
        kind,
        zone,
        elapsed_s: 0.0,
        duration_s: kind.duration_s(),
    }
}

fn best_ifak_heal_zone(medical: &PlayerMedicalState) -> Option<BodyZone> {
    let mut best: Option<(BodyZone, bool, f32)> = None;
    for zone in BodyZone::ALL {
        let z = medical.zone(zone);
        if z.hp <= 0.0 || z.max_hp <= 0.0 {
            continue;
        }
        let ceiling = z.healable_hp_ceiling();
        let missing = (ceiling - z.hp).max(0.0);
        if missing < 0.5 {
            continue;
        }
        let is_vital = zone.is_vital();
        let missing_frac = missing / z.max_hp;
        let better = best.is_none_or(|(_, prev_vital, prev_frac)| {
            (is_vital && !prev_vital) || (is_vital == prev_vital && missing_frac > prev_frac)
        });
        if better {
            best = Some((zone, is_vital, missing_frac));
        }
    }
    best.map(|(zone, _, _)| zone)
}

/// Selects the highest-priority self-treatment action available for this NPC's current injuries:
/// `Tourniquet > Bandage > Painkiller > Splint > IFAK`.
#[must_use]
pub fn select_best_med_action(
    medical: &PlayerMedicalState,
    utility: &NpcUtilityState,
) -> Option<ActiveNpcMedAction> {
    if medical.life_state != LifeState::Alive {
        return None;
    }

    // Priority 1: Tourniquet (3.5 s) if any limb zone has heavy bleeding.
    if utility.tourniquets > 0 {
        let mut best_limb: Option<(BodyZone, f32)> = None;
        for zone in [
            BodyZone::LeftLeg,
            BodyZone::RightLeg,
            BodyZone::LeftArm,
            BodyZone::RightArm,
        ] {
            let z = medical.zone(zone);
            if let Some(sev) = z
                .iter_wounds()
                .filter(|w| w.kind == WoundKind::HeavyBleed)
                .map(|w| w.severity_01)
                .reduce(f32::max)
                && best_limb.is_none_or(|(_, prev)| sev > prev)
            {
                best_limb = Some((zone, sev));
            }
        }
        if let Some((zone, _)) = best_limb {
            return Some(make_med_action(NpcMedActionKind::Tourniquet, zone));
        }
    }

    // Priority 2: Bandage / tamponade (3.6 s) on any zone with active bleeding.
    if utility.bandages > 0 {
        let mut best_bleed: Option<(BodyZone, u8, f32)> = None;
        for zone in BodyZone::ALL {
            let z = medical.zone(zone);
            let heavy_sev = z
                .iter_wounds()
                .filter(|w| w.kind == WoundKind::HeavyBleed)
                .map(|w| w.severity_01)
                .reduce(f32::max);
            let light_sev = z
                .iter_wounds()
                .filter(|w| w.kind == WoundKind::LightBleed)
                .map(|w| w.severity_01)
                .reduce(f32::max);
            let candidate = if let Some(sev) = heavy_sev {
                let tier = if zone.is_vital() { 3 } else { 2 };
                Some((tier, sev))
            } else if let Some(sev) = light_sev {
                let tier = u8::from(zone.is_vital());
                Some((tier, sev))
            } else if z.bleeding {
                Some((0, 0.25))
            } else {
                None
            };
            if let Some((tier, sev)) = candidate
                && best_bleed.is_none_or(|(_, prev_tier, prev_sev)| {
                    tier > prev_tier || (tier == prev_tier && sev > prev_sev)
                })
            {
                best_bleed = Some((zone, tier, sev));
            }
        }
        if let Some((zone, _, _)) = best_bleed {
            return Some(make_med_action(NpcMedActionKind::Bandage, zone));
        }
    }

    // Priority 3: Painkiller (2.0 s) if limping or high pain while analgesia < 0.70.
    let active_analgesia = if medical.meta.painkiller_s > 0.0 {
        medical.meta.painkiller_strength
    } else if medical.meta.adrenaline_s > 0.0 {
        0.85
    } else {
        0.0
    };
    let current_pain = medical.meta.effective_pain_01.max(medical.meta.pain_01);
    if utility.painkillers > 0
        && active_analgesia < 0.70
        && (medical.limp_mode != LimpMode::None || current_pain >= 0.45)
    {
        return Some(make_med_action(NpcMedActionKind::Painkiller, BodyZone::Head));
    }

    // Priority 4: Splint (4.2 s) if any leg/arm has a fracture (legs prioritized over arms).
    if utility.splints > 0 {
        for zone in [
            BodyZone::LeftLeg,
            BodyZone::RightLeg,
            BodyZone::LeftArm,
            BodyZone::RightArm,
        ] {
            let z = medical.zone(zone);
            if z.fractured || z.has_wound(WoundKind::Fracture) {
                return Some(make_med_action(NpcMedActionKind::Splint, zone));
            }
        }
    }

    // Priority 5: IFAK (4.0 s) if total HP < 72% healable ceiling or any vital zone < 65%.
    if utility.ifaks > 0 {
        let total_hp = medical.total_hp();
        let total_ceiling: f32 = medical
            .zones
            .iter()
            .map(|z| z.healable_hp_ceiling().max(0.0))
            .sum();
        let vital_low = [BodyZone::Head, BodyZone::Thorax].into_iter().any(|vz| {
            let z = medical.zone(vz);
            let ceiling = z.healable_hp_ceiling();
            z.hp > 0.0 && z.hp + 0.5 < ceiling && z.hp < 0.65 * z.max_hp
        });
        let total_low = total_ceiling > 0.0 && total_hp < 0.72 * total_ceiling;
        if (vital_low || total_low)
            && let Some(zone) = best_ifak_heal_zone(medical)
        {
            return Some(make_med_action(NpcMedActionKind::Ifak, zone));
        }
    }

    None
}

/// Applies a completed NPC self-treatment action onto the real `PlayerMedicalState`,
/// consuming 1 matching medkit charge and recomputing pain/movement/weapon modifiers.
pub fn apply_completed_med_action(
    medical: &mut PlayerMedicalState,
    utility: &mut NpcUtilityState,
    action: ActiveNpcMedAction,
) -> bool {
    if medical.life_state != LifeState::Alive {
        return false;
    }

    let applied = match action.kind {
        NpcMedActionKind::Tourniquet => {
            if utility.tourniquets == 0 {
                return false;
            }
            let target_zone = if action.zone.is_limb()
                && medical.zone(action.zone).has_wound(WoundKind::HeavyBleed)
            {
                Some(action.zone)
            } else {
                [
                    BodyZone::LeftLeg,
                    BodyZone::RightLeg,
                    BodyZone::LeftArm,
                    BodyZone::RightArm,
                ]
                .into_iter()
                .find(|&z| medical.zone(z).has_wound(WoundKind::HeavyBleed))
            };
            let Some(zone) = target_zone else {
                return false;
            };
            let z = medical.zone_mut(zone);
            let mut removed_any = false;
            while z.remove_first_wound_of_kind(WoundKind::HeavyBleed).is_some() {
                removed_any = true;
            }
            if !removed_any {
                return false;
            }
            z.dressings_mask |= DRESS_TOURNIQUET;
            utility.tourniquets -= 1;
            true
        }
        NpcMedActionKind::Bandage => {
            if utility.bandages == 0 {
                return false;
            }
            let target_zone = {
                let z = medical.zone(action.zone);
                if z.bleeding
                    || z.has_wound(WoundKind::HeavyBleed)
                    || z.has_wound(WoundKind::LightBleed)
                {
                    Some(action.zone)
                } else {
                    BodyZone::ALL.into_iter().find(|&zone| {
                        let zz = medical.zone(zone);
                        zz.bleeding
                            || zz.has_wound(WoundKind::HeavyBleed)
                            || zz.has_wound(WoundKind::LightBleed)
                    })
                }
            };
            let Some(zone) = target_zone else {
                return false;
            };
            let z = medical.zone_mut(zone);
            if z.remove_first_wound_of_kind(WoundKind::HeavyBleed).is_some() {
                z.dressings_mask |= if zone.is_limb() {
                    DRESS_BANDAGE
                } else {
                    DRESS_TAMPONADE
                };
            } else if z.remove_first_wound_of_kind(WoundKind::LightBleed).is_some() {
                z.dressings_mask |= DRESS_BANDAGE;
            } else if z.bleeding {
                z.bleeding = false;
                z.dressings_mask |= DRESS_BANDAGE;
            } else {
                return false;
            }
            utility.bandages -= 1;
            true
        }
        NpcMedActionKind::Painkiller => {
            if utility.painkillers == 0 {
                return false;
            }
            // Analgin sets `painkiller_strength >= 0.78` (>= 0.75) and clears `LimpMode` on fractured legs.
            apply_blister_pills(medical, BlisterDrug::Analgin, 1);
            utility.painkillers -= 1;
            true
        }
        NpcMedActionKind::Splint => {
            if utility.splints == 0 {
                return false;
            }
            let target_zone = if action.zone.is_limb() {
                let z = medical.zone(action.zone);
                if z.fractured || z.has_wound(WoundKind::Fracture) {
                    Some(action.zone)
                } else {
                    None
                }
            } else {
                None
            }
            .or_else(|| {
                [
                    BodyZone::LeftLeg,
                    BodyZone::RightLeg,
                    BodyZone::LeftArm,
                    BodyZone::RightArm,
                ]
                .into_iter()
                .find(|&zone| {
                    let z = medical.zone(zone);
                    z.fractured || z.has_wound(WoundKind::Fracture)
                })
            });
            let Some(zone) = target_zone else {
                return false;
            };
            let z = medical.zone_mut(zone);
            let removed = z.remove_first_wound_of_kind(WoundKind::Fracture).is_some();
            if !removed && !z.fractured {
                return false;
            }
            z.fractured = false;
            z.dressings_mask |= DRESS_SPLINT;
            utility.splints -= 1;
            true
        }
        NpcMedActionKind::Ifak => {
            if utility.ifaks == 0 {
                return false;
            }
            let mut budget = NPC_IFAK_HEAL_BUDGET_HP;
            let mut healed_any = false;
            let mut order = [action.zone; 8];
            let mut len = 1usize;
            for zone in [
                BodyZone::Head,
                BodyZone::Thorax,
                BodyZone::Stomach,
                BodyZone::LeftLeg,
                BodyZone::RightLeg,
                BodyZone::LeftArm,
                BodyZone::RightArm,
            ] {
                if zone != action.zone
                    && let Some(slot) = order.get_mut(len)
                {
                    *slot = zone;
                    len += 1;
                }
            }
            for &zone in &order[..len] {
                if budget <= 0.05 {
                    break;
                }
                let z = medical.zone_mut(zone);
                if z.hp <= 0.0 {
                    continue;
                }
                let ceiling = z.healable_hp_ceiling();
                let missing = (ceiling - z.hp).max(0.0);
                if missing > 0.0 {
                    let grant = missing.min(budget);
                    z.hp = (z.hp + grant).min(ceiling);
                    budget -= grant;
                    healed_any = true;
                }
                if z.has_wound(WoundKind::Burn) {
                    let _ = z.remove_first_wound_of_kind(WoundKind::Burn);
                    healed_any = true;
                }
                if (z.dressings_mask & DRESS_TOURNIQUET) != 0 && z.hp >= z.max_hp * 0.50 {
                    z.dressings_mask &= !DRESS_TOURNIQUET;
                    z.dressings_mask |= DRESS_BANDAGE;
                }
            }
            if !healed_any {
                return false;
            }
            utility.ifaks -= 1;
            true
        }
    };

    if applied {
        recompute_pain(medical);
        medical.recompute_modifiers();
        if utility
            .active_med
            .is_some_and(|a| a.kind == action.kind && a.zone == action.zone)
        {
            utility.active_med = None;
        }
    }
    applied
}

/// Returns `true` when an in-progress NPC self-treatment must be aborted immediately
/// (without consuming the medkit item).
#[must_use]
pub fn should_cancel_med_action(
    enemy_has_los: bool,
    enemy_dist_m: f64,
    took_damage_this_tick: bool,
    nearest_grenade_m: f64,
) -> bool {
    let close_los = enemy_has_los && enemy_dist_m.is_finite() && enemy_dist_m < 14.0;
    let grenade_danger = nearest_grenade_m.is_finite() && nearest_grenade_m < 6.0;
    close_los || took_damage_this_tick || grenade_danger
}

/// Returns `true` when an NPC should switch from its empty/reloading primary to a sidearm in CQB.
#[must_use]
pub fn should_swap_to_sidearm(
    npc_mag_rounds: u8,
    reload_timer_s: f32,
    enemy_dist_m: f64,
    utility: &NpcUtilityState,
) -> bool {
    let primary_unavailable =
        npc_mag_rounds == 0 || (reload_timer_s.is_finite() && reload_timer_s > 0.0);
    let has_sidearm = utility
        .sidearm_preset
        .is_some_and(|preset| preset != NpcWeaponPreset::None);
    primary_unavailable
        && enemy_dist_m.is_finite()
        && enemy_dist_m >= 0.0
        && enemy_dist_m < CQB_SIDEARM_MAX_RANGE_M
        && !utility.using_sidearm
        && has_sidearm
}

/// Returns `true` when an NPC can deliver a close-quarters weapon-stock bash instead of firing.
#[must_use]
pub fn can_cqb_melee_bash(
    enemy_dist_m: f64,
    mag_rounds: u8,
    reload_timer_s: f32,
    melee_cooldown_s: f32,
) -> bool {
    let cannot_shoot = mag_rounds == 0 || (reload_timer_s.is_finite() && reload_timer_s > 0.0);
    let off_cooldown = melee_cooldown_s.is_finite() && melee_cooldown_s <= 0.0;
    enemy_dist_m.is_finite()
        && enemy_dist_m >= 0.0
        && enemy_dist_m <= CQB_MELEE_MAX_RANGE_M
        && cannot_shoot
        && off_cooldown
}

/// Blunt thorax damage and camera/aim flinch strength for a close-quarters rifle stock bash.
#[must_use]
pub const fn cqb_melee_damage_and_flinch() -> (f32, f32) {
    (22.0, 0.75)
}

#[cfg(test)]
mod tests {
    use sector0_medical::WoundInstance;

    use super::*;

    fn add_test_wound(medical: &mut PlayerMedicalState, zone: BodyZone, kind: WoundKind, sev: f32) {
        let wid = medical.alloc_wound_id();
        medical.zone_mut(zone).add_wound(WoundInstance {
            wound_id: wid,
            kind,
            severity_01: sev,
            surface_side: 0,
            surface_u: 0.5,
            surface_v: 0.5,
        });
        recompute_pain(medical);
        medical.recompute_modifiers();
    }

    fn full_med_utility() -> NpcUtilityState {
        NpcUtilityState {
            bandages: 2,
            tourniquets: 2,
            painkillers: 2,
            ifaks: 2,
            splints: 2,
            sidearm_preset: Some(NpcWeaponPreset::Glock17),
            primary_preset: NpcWeaponPreset::Ak12,
            ..NpcUtilityState::default()
        }
    }

    #[test]
    fn tagged_npc_net_id_always_sets_bit_31() {
        for id in [0_u32, 1, 42, 999_999, 0x7FFF_FFFF, 0x8000_0005] {
            let tagged = tagged_npc_net_id(id);
            assert!(
                tagged >= NPC_NET_ID_TAG,
                "bit 31 must be set for npc_id={id}, got {tagged:#x}"
            );
            assert_eq!(tagged & NPC_NET_ID_TAG, NPC_NET_ID_TAG);
            assert_eq!(tagged & 0x7FFF_FFFF, id & 0x7FFF_FFFF);
        }
    }

    #[test]
    fn solve_grenade_arc_handles_range_ally_safety_and_smoke() {
        let from = glam::DVec3::new(0.0, 1.4, 0.0);
        let target_15m = glam::DVec3::new(15.0, 0.0, 0.0);

        // Open 15 m frag throw succeeds and lands on target under gravity.
        let vel = solve_grenade_arc(None, from, target_15m, &[], false)
            .expect("open 15 m frag throw should solve");
        let speed = vel.length();
        assert!(
            (GRENADE_SOLVER_MIN_SPEED_MPS..=GRENADE_SOLVER_MAX_SPEED_MPS).contains(&speed),
            "launch speed {speed} out of clamp range"
        );
        let t = 15.0 / vel.x;
        let landed = from
            + vel * t
            + glam::DVec3::new(0.0, -0.5 * f64::from(GRENADE_GRAVITY_MPS2) * t * t, 0.0);
        assert!(
            landed.distance(target_15m) < 0.05,
            "parabola should land near target: landed={landed:?} target={target_15m:?}"
        );

        // Frag rejects when an ally is within 6.5 m of target, but allows when ally is outside 6.5 m.
        let near_ally = [glam::DVec3::new(15.0, 0.0, 6.0)];
        assert!(solve_grenade_arc(None, from, target_15m, &near_ally, false).is_none());
        let edge_ally = [glam::DVec3::new(15.0, 0.0, 6.5)];
        assert!(solve_grenade_arc(None, from, target_15m, &edge_ally, false).is_none());
        let safe_ally = [glam::DVec3::new(15.0, 0.0, 7.0)];
        assert!(solve_grenade_arc(None, from, target_15m, &safe_ally, false).is_some());

        // Smoke allows throwing right next to an ally and down to 4 m.
        assert!(solve_grenade_arc(None, from, target_15m, &near_ally, true).is_some());
        let smoke_5m = glam::DVec3::new(5.0, 0.0, 0.0);
        assert!(solve_grenade_arc(None, from, smoke_5m, &near_ally, true).is_some());

        // Frag rejects out-of-range throws (< 8 m or > 28 m).
        assert!(solve_grenade_arc(None, from, glam::DVec3::new(7.5, 1.4, 0.0), &[], false).is_none());
        assert!(solve_grenade_arc(None, from, glam::DVec3::new(28.5, 1.4, 0.0), &[], false).is_none());

        // Smoke rejects out-of-range throws (< 4 m or > 24 m).
        assert!(solve_grenade_arc(None, from, glam::DVec3::new(3.5, 1.4, 0.0), &[], true).is_none());
        assert!(solve_grenade_arc(None, from, glam::DVec3::new(24.5, 1.4, 0.0), &[], true).is_none());

        // Steep uphill frag throw requiring 22..=28 m/s solves cleanly with the raised 28 m/s cap.
        let uphill_target = glam::DVec3::new(20.0, 20.4, 0.0);
        let uphill_vel = solve_grenade_arc(None, from, uphill_target, &[], false)
            .expect("steep uphill frag throw within 28 m/s should solve");
        let uphill_speed = uphill_vel.length();
        assert!(
            uphill_speed > 22.0 && uphill_speed <= GRENADE_SOLVER_MAX_SPEED_MPS,
            "expected uphill launch speed in (22.0, 28.0], got {uphill_speed}"
        );
    }

    #[test]
    fn med_priority_order_and_real_state_application() {
        let mut medical = PlayerMedicalState::new();
        let mut utility = full_med_utility();

        // Inflict every injury class simultaneously: limb heavy bleed, torso light bleed,
        // leg fracture (triggers LimpMode + pain >= 0.45), lodged shrapnel, and low thorax HP.
        add_test_wound(&mut medical, BodyZone::LeftArm, WoundKind::HeavyBleed, 0.85);
        add_test_wound(&mut medical, BodyZone::Thorax, WoundKind::LightBleed, 0.60);
        add_test_wound(&mut medical, BodyZone::LeftLeg, WoundKind::Fracture, 0.80);
        add_test_wound(
            &mut medical,
            BodyZone::Thorax,
            WoundKind::LodgedShrapnel,
            0.50,
        );
        medical.zone_mut(BodyZone::Thorax).hp = 30.0;
        recompute_pain(&mut medical);
        medical.recompute_modifiers();
        assert_ne!(medical.limp_mode, LimpMode::None);

        // 1) Tourniquet beats everything else for a limb heavy bleed.
        let a1 = select_best_med_action(&medical, &utility).expect("should select tourniquet");
        assert_eq!(a1.kind, NpcMedActionKind::Tourniquet);
        assert_eq!(a1.zone, BodyZone::LeftArm);
        assert!(apply_completed_med_action(&mut medical, &mut utility, a1));
        assert_eq!(utility.tourniquets, 1);
        assert!(!medical.zone(BodyZone::LeftArm).has_wound(WoundKind::HeavyBleed));
        assert_ne!(medical.zone(BodyZone::LeftArm).dressings_mask & DRESS_TOURNIQUET, 0);

        // 2) Bandage stops remaining light bleed.
        let a2 = select_best_med_action(&medical, &utility).expect("should select bandage");
        assert_eq!(a2.kind, NpcMedActionKind::Bandage);
        assert_eq!(a2.zone, BodyZone::Thorax);
        assert!(apply_completed_med_action(&mut medical, &mut utility, a2));
        assert_eq!(utility.bandages, 1);
        assert!(!medical.any_bleeding());

        // 3) Painkiller raises analgesia >= 0.75 and clears LimpMode on the fractured leg.
        let a3 = select_best_med_action(&medical, &utility).expect("should select painkiller");
        assert_eq!(a3.kind, NpcMedActionKind::Painkiller);
        assert!(apply_completed_med_action(&mut medical, &mut utility, a3));
        assert_eq!(utility.painkillers, 1);
        assert!(medical.meta.painkiller_s > 0.0);
        assert!(medical.meta.painkiller_strength >= 0.75);
        assert_eq!(medical.limp_mode, LimpMode::None);

        // 4) Splint fixes the leg fracture.
        let a4 = select_best_med_action(&medical, &utility).expect("should select splint");
        assert_eq!(a4.kind, NpcMedActionKind::Splint);
        assert_eq!(a4.zone, BodyZone::LeftLeg);
        assert!(apply_completed_med_action(&mut medical, &mut utility, a4));
        assert_eq!(utility.splints, 1);
        assert!(!medical.zone(BodyZone::LeftLeg).fractured);
        assert_ne!(medical.zone(BodyZone::LeftLeg).dressings_mask & DRESS_SPLINT, 0);

        // 5) IFAK restores Thorax HP up to healable_hp_ceiling() (capped at 75% due to shrapnel).
        let ceiling = medical.zone(BodyZone::Thorax).healable_hp_ceiling();
        assert!(ceiling < medical.zone(BodyZone::Thorax).max_hp);
        let a5 = select_best_med_action(&medical, &utility).expect("should select ifak");
        assert_eq!(a5.kind, NpcMedActionKind::Ifak);
        assert_eq!(a5.zone, BodyZone::Thorax);
        assert!(apply_completed_med_action(&mut medical, &mut utility, a5));
        assert_eq!(utility.ifaks, 1);
        let thorax_hp = medical.zone(BodyZone::Thorax).hp;
        assert!(thorax_hp > 30.0);
        assert!(
            thorax_hp <= ceiling + 1e-4,
            "IFAK must never exceed healable_hp_ceiling ({ceiling}), got {thorax_hp}"
        );
    }

    #[test]
    fn med_cancellation_triggers_without_consuming_charges() {
        let mut utility = full_med_utility();
        utility.active_med = Some(make_med_action(NpcMedActionKind::Bandage, BodyZone::Thorax));
        let initial_bandages = utility.bandages;

        // Safe behind cover: no cancel.
        assert!(!should_cancel_med_action(false, 8.0, false, 12.0));
        assert!(!should_cancel_med_action(true, 18.0, false, 12.0));

        // Close LOS (< 14 m), taking damage, or nearby grenade (< 6 m) all cancel cleanly.
        assert!(should_cancel_med_action(true, 13.5, false, 20.0));
        assert!(should_cancel_med_action(false, 40.0, true, 20.0));
        assert!(should_cancel_med_action(false, 40.0, false, 5.5));

        if should_cancel_med_action(true, 10.0, false, 20.0) {
            utility.active_med = None;
        }
        assert!(utility.active_med.is_none());
        assert_eq!(
            utility.bandages, initial_bandages,
            "canceling self-treatment must never consume medkit charges"
        );
    }

    #[test]
    fn cqb_sidearm_swap_and_melee_bash_rules() {
        let mut utility = full_med_utility();

        // Empty mag or active reload at < 10 m triggers sidearm swap.
        assert!(should_swap_to_sidearm(0, 0.0, 7.5, &utility));
        assert!(should_swap_to_sidearm(10, 1.2, 9.5, &utility));
        // Loaded and not reloading, or enemy >= 10 m: no swap.
        assert!(!should_swap_to_sidearm(15, 0.0, 5.0, &utility));
        assert!(!should_swap_to_sidearm(0, 0.0, 10.5, &utility));

        // Already using sidearm or no sidearm: no swap.
        utility.using_sidearm = true;
        assert!(!should_swap_to_sidearm(0, 0.0, 5.0, &utility));
        utility.using_sidearm = false;
        utility.sidearm_preset = None;
        assert!(!should_swap_to_sidearm(0, 0.0, 5.0, &utility));

        // Close-quarters stock bash at <= 2.0 m when unable to shoot and off cooldown.
        assert!(can_cqb_melee_bash(2.0, 0, 0.0, 0.0));
        assert!(can_cqb_melee_bash(1.4, 8, 0.8, 0.0));
        assert!(!can_cqb_melee_bash(2.1, 0, 0.0, 0.0));
        assert!(!can_cqb_melee_bash(1.5, 8, 0.0, 0.0));
        assert!(!can_cqb_melee_bash(1.5, 0, 0.0, 0.4));

        let (dmg, flinch) = cqb_melee_damage_and_flinch();
        assert!((dmg - 22.0).abs() < 1e-5);
        assert!((flinch - 0.75).abs() < 1e-5);
    }

    #[test]
    fn frag_rejects_near_vertical_stairwell_lob_and_release_checks_blocking_ally() {
        let from = glam::DVec3::new(0.0, 1.4, 0.0);
        // 3D dist = sqrt(3^2 + 8^2) = 8.54 m >= 8 m, but horizontal dist = 3 m (< 7.5 m) -> reject!
        let stairwell_above = glam::DVec3::new(3.0, 9.4, 0.0);
        assert!(
            solve_grenade_arc(None, from, stairwell_above, &[], false).is_none(),
            "near-vertical stairwell frag would drop back on thrower and must be rejected"
        );

        let vel = glam::DVec3::new(12.0, 4.0, 0.0);
        let hand = glam::DVec3::new(0.3, 1.5, 0.0);
        // Ally directly in front of throw lane (2 m ahead) blocks frag release, but does not block smoke.
        let blocking_ally = [glam::DVec3::new(2.0, 0.0, 0.0)];
        assert!(!is_grenade_release_clear(None, from, hand, vel, false, &blocking_ally));
        assert!(is_grenade_release_clear(None, from, hand, vel, true, &blocking_ally));
        // Ally standing behind thrower does not block release.
        let behind_ally = [glam::DVec3::new(-2.0, 0.0, 0.0)];
        assert!(is_grenade_release_clear(None, from, hand, vel, false, &behind_ally));
    }
}
