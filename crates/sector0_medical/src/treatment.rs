use std::collections::HashMap;

use crate::metabolism::{
    BlisterDrug, SyringeDrug, apply_blister_pills, apply_syringe_dose, recompute_pain,
    revive_downed_with_adrenaline, revive_downed_with_ifak,
};
use crate::zones::{
    BodyZone, DRESS_BANDAGE, DRESS_PLASTER, DRESS_SPLINT, DRESS_TAMPONADE, DRESS_TOURNIQUET,
    LifeState, PlayerMedicalState, WoundKind,
};

const MIN_STEP_DWELL_WRAP_S: f32 = 0.35;
const MIN_STEP_DWELL_PLASTER_S: f32 = 1.05;
const MIN_STEP_DWELL_IFAK_TICK_S: f32 = 0.30;
const MIN_STEP_DWELL_QUICK_DRUG_S: f32 = 0.25;
const IFAK_HEAL_PER_TICK: f32 = 15.0;
const IFAK_REVIVE_TOTAL_CHARGE: u16 = 60;
const IFAK_TAMPONADE_TOTAL_CHARGE: u16 = 45;

/// Canonical medical item kinds handled by `TreatmentLedger`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MedItemKind {
    FieldPlaster,
    AsepticBandage,
    TourniquetCat,
    AluSplint,
    IfakMedkit,
    CmsKit,
    AnalginBlister,
    CharcoalBlister,
    AdrenalineSyringe,
    MorphineSyringe,
}

impl MedItemKind {
    pub fn from_item_id(id: &str) -> Option<Self> {
        match id {
            "field_plaster" => Some(Self::FieldPlaster),
            "aseptic_bandage" => Some(Self::AsepticBandage),
            "tourniquet_cat" => Some(Self::TourniquetCat),
            "alu_splint" => Some(Self::AluSplint),
            "ifak_medkit" => Some(Self::IfakMedkit),
            "cms_kit" => Some(Self::CmsKit),
            "analgin_blister" => Some(Self::AnalginBlister),
            "charcoal_blister" => Some(Self::CharcoalBlister),
            "adrenaline_syringe" => Some(Self::AdrenalineSyringe),
            "morphine_syringe" => Some(Self::MorphineSyringe),
            _ => None,
        }
    }

    pub const fn is_quick_self_item(self) -> bool {
        matches!(
            self,
            Self::FieldPlaster
                | Self::AnalginBlister
                | Self::CharcoalBlister
                | Self::AdrenalineSyringe
                | Self::MorphineSyringe
        )
    }

    pub const fn is_syringe(self) -> bool {
        matches!(self, Self::AdrenalineSyringe | Self::MorphineSyringe)
    }

    pub const fn is_blister(self) -> bool {
        matches!(self, Self::AnalginBlister | Self::CharcoalBlister)
    }
}

/// Target entity being inspected or treated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TargetRef {
    SelfPlayer(u32),
    AllyPlayer(u32),
    RagdollNpc(u32),
}

impl TargetRef {
    pub const fn is_self(self) -> bool {
        matches!(self, Self::SelfPlayer(_))
    }

    pub const fn target_kind_wire(self) -> u8 {
        match self {
            Self::SelfPlayer(_) => 0,
            Self::AllyPlayer(_) => 1,
            Self::RagdollNpc(_) => 2,
        }
    }

    pub const fn target_id(self) -> u32 {
        match self {
            Self::SelfPlayer(id) | Self::AllyPlayer(id) | Self::RagdollNpc(id) => id,
        }
    }
}

/// Medic's current vehicle enclosure / motion context for cab-cramp checks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CabContext {
    OnFoot,
    OpenVehicle { speed_mps: f32 },
    EnclosedVehicle { speed_mps: f32 },
}

/// Individual step commit tags matching wire `MedicalActionCommit (0x29)`.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StepCommitKind {
    Plaster = 0,
    BandageWrapStep = 1,
    TourniquetTurn = 2,
    TourniquetLock = 3,
    SplintStrap = 4,
    IfakTick = 5,
    CmsExtract = 6,
    CmsStaple = 7,
    BlisterTake = 8,
    SyringeInject = 9,
    IfakReviveTick = 10,
    TamponadeStep = 11,
}

impl StepCommitKind {
    pub const fn from_wire(tag: u8) -> Option<Self> {
        match tag {
            0 => Some(Self::Plaster),
            1 => Some(Self::BandageWrapStep),
            2 => Some(Self::TourniquetTurn),
            3 => Some(Self::TourniquetLock),
            4 => Some(Self::SplintStrap),
            5 => Some(Self::IfakTick),
            6 => Some(Self::CmsExtract),
            7 => Some(Self::CmsStaple),
            8 => Some(Self::BlisterTake),
            9 => Some(Self::SyringeInject),
            10 => Some(Self::IfakReviveTick),
            11 => Some(Self::TamponadeStep),
            _ => None,
        }
    }
}

/// Typed rejection reasons mapped directly onto `MedicalSessionAck (0x2A)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SessionRejectReason {
    CabCramped,
    TargetBusy,
    OutOfRange,
    InvalidItemOrTarget,
    StepTooFast,
    TargetDead,
}

/// Internal mode chosen when a treatment session starts so step commits stay unambiguous.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionMode {
    PlasterLightBleed,
    BandageLightBleed,
    BandageTorsoTamponade,
    TourniquetLimb,
    SplintFracture,
    IfakHealZone,
    IfakTorsoTamponade,
    IfakReviveDowned,
    CmsShrapnelOnly,
    CmsSurgeryWithExtract,
    CmsSurgeryStapleOnly,
    BlisterOral,
    SyringeDose,
}

/// Active server-authoritative treatment session.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActiveSession {
    pub session_id: u32,
    pub medic_id: u32,
    pub target: TargetRef,
    pub zone: BodyZone,
    pub wound_id: u8,
    pub item: MedItemKind,
    pub item_slot: u8,
    pub mode: SessionMode,
    pub required_steps: u8,
    pub completed_steps: u8,
    pub shrapnel_extracted: bool,
    pub started_at_s: f32,
    pub last_step_time_s: f32,
}

/// Result returned from `TreatmentLedger::commit_step`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionCommitOutcome {
    StepProgress {
        completed_steps: u8,
        required_steps: u8,
        consume_charges: u16,
    },
    Completed {
        consume_charges: u16,
    },
}

/// Hook for future faction/team filtering (`true` for all living/downed targets in sandbox v1).
pub const fn can_treat_target(_medic_team: Option<u8>, _target_team: Option<u8>) -> bool {
    true
}

fn scale_steps(base_min: u8, base_max: u8, severity_01: f32, arm_speed_mult: f32) -> u8 {
    let sev = if severity_01.is_finite() {
        severity_01.clamp(0.25, 1.0)
    } else {
        0.5
    };
    let span = f32::from(base_max.saturating_sub(base_min));
    let raw = f32::from(base_min) + span * ((sev - 0.25) / 0.75);
    let arm_penalty = if arm_speed_mult < 0.70 { 1.0 } else { 0.0 };
    (raw.round() + arm_penalty).clamp(f32::from(base_min), f32::from(base_max) + 1.0) as u8
}

fn validate_cab_context(
    item: MedItemKind,
    zone: BodyZone,
    target: TargetRef,
    cab: CabContext,
) -> Result<(), SessionRejectReason> {
    match cab {
        CabContext::OnFoot => Ok(()),
        CabContext::OpenVehicle { speed_mps } => {
            if !target.is_self() {
                return Err(SessionRejectReason::CabCramped);
            }
            let spd = if speed_mps.is_finite() {
                speed_mps.abs()
            } else {
                0.0
            };
            if item == MedItemKind::CmsKit && spd > 1.0 {
                return Err(SessionRejectReason::CabCramped);
            }
            Ok(())
        }
        CabContext::EnclosedVehicle { .. } => {
            if !target.is_self() {
                return Err(SessionRejectReason::CabCramped);
            }
            if item.is_quick_self_item() {
                return Ok(());
            }
            if item == MedItemKind::CmsKit {
                return Err(SessionRejectReason::CabCramped);
            }
            if item == MedItemKind::AluSplint && zone.is_leg() {
                return Err(SessionRejectReason::CabCramped);
            }
            // Enclosed cab permits bandage/tourniquet/IFAK/splint on arms, head, and thorax (no legs/stomach).
            if matches!(
                zone,
                BodyZone::Head | BodyZone::Thorax | BodyZone::LeftArm | BodyZone::RightArm
            ) {
                Ok(())
            } else {
                Err(SessionRejectReason::CabCramped)
            }
        }
    }
}

fn classify_session_mode(
    target: TargetRef,
    target_state: &PlayerMedicalState,
    zone: BodyZone,
    wound_id: u8,
    item: MedItemKind,
    arm_speed_mult: f32,
) -> Result<(SessionMode, u8), SessionRejectReason> {
    if target_state.life_state == LifeState::Dead {
        return Err(SessionRejectReason::TargetDead);
    }
    let z = target_state.zone(zone);
    let specific_wound = if wound_id > 0 {
        z.find_wound(wound_id).copied()
    } else {
        None
    };

    match item {
        MedItemKind::AnalginBlister | MedItemKind::CharcoalBlister => {
            if !target.is_self() || target_state.life_state != LifeState::Alive {
                return Err(SessionRejectReason::InvalidItemOrTarget);
            }
            Ok((SessionMode::BlisterOral, 1))
        }
        MedItemKind::AdrenalineSyringe | MedItemKind::MorphineSyringe => {
            Ok((SessionMode::SyringeDose, 1))
        }
        MedItemKind::FieldPlaster => {
            let wound = specific_wound
                .filter(|w| w.kind == WoundKind::LightBleed)
                .or_else(|| {
                    z.iter_wounds()
                        .find(|w| w.kind == WoundKind::LightBleed)
                        .copied()
                })
                .ok_or(SessionRejectReason::InvalidItemOrTarget)?;
            if wound.severity_01 > 0.65 {
                return Err(SessionRejectReason::InvalidItemOrTarget);
            }
            Ok((SessionMode::PlasterLightBleed, 1))
        }
        MedItemKind::AsepticBandage => {
            // Check HeavyBleed on non-limb (Head/Thorax/Stomach) -> tight tamponade (6..8 steps).
            if !zone.is_limb() {
                let heavy = specific_wound
                    .filter(|w| w.kind == WoundKind::HeavyBleed)
                    .or_else(|| {
                        z.iter_wounds()
                            .find(|w| w.kind == WoundKind::HeavyBleed)
                            .copied()
                    });
                if let Some(w) = heavy {
                    let steps = scale_steps(6, 8, w.severity_01, arm_speed_mult).min(8);
                    return Ok((SessionMode::BandageTorsoTamponade, steps));
                }
            }
            let light = specific_wound
                .filter(|w| w.kind == WoundKind::LightBleed)
                .or_else(|| {
                    z.iter_wounds()
                        .find(|w| w.kind == WoundKind::LightBleed)
                        .copied()
                })
                .ok_or(SessionRejectReason::InvalidItemOrTarget)?;
            let steps = scale_steps(4, 6, light.severity_01, arm_speed_mult).min(7);
            Ok((SessionMode::BandageLightBleed, steps))
        }
        MedItemKind::TourniquetCat => {
            if !zone.is_limb() {
                return Err(SessionRejectReason::InvalidItemOrTarget);
            }
            let heavy = specific_wound
                .filter(|w| w.kind == WoundKind::HeavyBleed)
                .or_else(|| {
                    z.iter_wounds()
                        .find(|w| w.kind == WoundKind::HeavyBleed)
                        .copied()
                })
                .ok_or(SessionRejectReason::InvalidItemOrTarget)?;
            // 3..5 ratchet turns + 1 final clip lock.
            let turns = scale_steps(3, 5, heavy.severity_01, arm_speed_mult).min(5);
            Ok((SessionMode::TourniquetLimb, turns + 1))
        }
        MedItemKind::AluSplint => {
            let frac = specific_wound
                .filter(|w| w.kind == WoundKind::Fracture)
                .or_else(|| {
                    z.iter_wounds()
                        .find(|w| w.kind == WoundKind::Fracture)
                        .copied()
                })
                .ok_or(SessionRejectReason::InvalidItemOrTarget)?;
            let straps = scale_steps(2, 3, frac.severity_01, arm_speed_mult).min(3);
            Ok((SessionMode::SplintFracture, straps))
        }
        MedItemKind::IfakMedkit => {
            // 1. Hemostatic tamponade for HeavyBleed on Head/Thorax/Stomach (works on both Alive and Downed).
            if !zone.is_limb() && z.has_wound(WoundKind::HeavyBleed) {
                return Ok((SessionMode::IfakTorsoTamponade, 3));
            }
            // 2. Revive Downed target on vital zone once all bleeds are stopped.
            if matches!(target_state.life_state, LifeState::Downed { .. }) {
                if !zone.is_vital() || target_state.any_bleeding() {
                    return Err(SessionRejectReason::InvalidItemOrTarget);
                }
                return Ok((SessionMode::IfakReviveDowned, 4));
            }
            // 3. Standard HP & burn healing (requires hp > 0 and no active bleeds on zone).
            if z.hp <= 0.0 || z.bleeding {
                return Err(SessionRejectReason::InvalidItemOrTarget);
            }
            let ceiling = z.healable_hp_ceiling();
            let missing = (ceiling - z.hp).max(0.0);
            if missing < 0.5 && !z.has_wound(WoundKind::Burn) {
                return Err(SessionRejectReason::InvalidItemOrTarget);
            }
            let ticks = ((missing / IFAK_HEAL_PER_TICK).ceil() as u8).clamp(1, 6);
            Ok((SessionMode::IfakHealZone, ticks))
        }
        MedItemKind::CmsKit => {
            if zone.is_vital() {
                return Err(SessionRejectReason::InvalidItemOrTarget);
            }
            let has_shrapnel = z.has_wound(WoundKind::LodgedShrapnel);
            if z.hp > 0.0 {
                if !has_shrapnel {
                    return Err(SessionRejectReason::InvalidItemOrTarget);
                }
                return Ok((SessionMode::CmsShrapnelOnly, 1));
            }
            let sev = z
                .iter_wounds()
                .map(|w| w.severity_01)
                .fold(0.5_f32, f32::max);
            let staples = scale_steps(3, 5, sev, arm_speed_mult).min(5);
            if has_shrapnel {
                Ok((SessionMode::CmsSurgeryWithExtract, staples + 1))
            } else {
                Ok((SessionMode::CmsSurgeryStapleOnly, staples))
            }
        }
    }
}

/// High bit in `StepCommitKind::BlisterTake`'s `param_u8` indicates a 6-bit cell bitmask (`0x01..=0x3F`).
pub const BLISTER_MASK_FLAG: u8 = 0x80;

/// Decodes `BlisterTake` wire `param_u8` into `(pill_count, explicit_6bit_cell_mask)`.
#[must_use]
pub fn decode_blister_param(param_u8: u8) -> Option<(u8, Option<u8>)> {
    if (param_u8 & BLISTER_MASK_FLAG) != 0 {
        let mask = param_u8 & 0x3F;
        let count = mask.count_ones() as u8;
        if count == 0 || count > 6 {
            return None;
        }
        Some((count, Some(mask)))
    } else if (1..=6).contains(&param_u8) {
        Some((param_u8, None))
    } else {
        None
    }
}

/// Minimum charges required upfront to start a procedure mode without stalling at the final step.
#[must_use]
pub const fn required_min_charges(mode: SessionMode) -> u16 {
    match mode {
        SessionMode::IfakReviveDowned => IFAK_REVIVE_TOTAL_CHARGE,
        SessionMode::IfakTorsoTamponade => IFAK_TAMPONADE_TOTAL_CHARGE,
        _ => 1,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ZoneLockTarget {
    Player(u32),
    Npc(u32),
}

impl ZoneLockTarget {
    const fn from_target(target: TargetRef) -> Self {
        match target {
            TargetRef::SelfPlayer(id) | TargetRef::AllyPlayer(id) => Self::Player(id),
            TargetRef::RagdollNpc(id) => Self::Npc(id),
        }
    }
}

/// Server-authoritative registry of active medical treatment sessions and per-zone locks.
#[derive(Debug, Clone, Default)]
pub struct TreatmentLedger {
    next_session_id: u32,
    sessions: HashMap<u32, ActiveSession>,
    zone_locks: HashMap<(ZoneLockTarget, BodyZone), u32>,
}

impl TreatmentLedger {
    pub fn new() -> Self {
        Self {
            next_session_id: 1,
            sessions: HashMap::new(),
            zone_locks: HashMap::new(),
        }
    }

    pub fn session(&self, session_id: u32) -> Option<&ActiveSession> {
        self.sessions.get(&session_id)
    }

    pub fn active_session_for_medic(&self, medic_id: u32) -> Option<&ActiveSession> {
        self.sessions.values().find(|s| s.medic_id == medic_id)
    }

    pub fn iter_sessions(&self) -> impl Iterator<Item = &ActiveSession> {
        self.sessions.values()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start_session(
        &mut self,
        medic_id: u32,
        medic_state: &PlayerMedicalState,
        target: TargetRef,
        target_state: &PlayerMedicalState,
        zone: BodyZone,
        wound_id: u8,
        item: MedItemKind,
        item_slot: u8,
        cab: CabContext,
        now_s: f32,
    ) -> Result<ActiveSession, SessionRejectReason> {
        if !now_s.is_finite() || medic_state.life_state != LifeState::Alive {
            return Err(SessionRejectReason::InvalidItemOrTarget);
        }
        validate_cab_context(item, zone, target, cab)?;
        let (mode, required_steps) = classify_session_mode(
            target,
            target_state,
            zone,
            wound_id,
            item,
            medic_state.weapon_mods.med_procedure_speed_mult,
        )?;

        // Check concurrent zone lock (another medic already treating this target+zone, regardless of self vs ally).
        let lock_key = (ZoneLockTarget::from_target(target), zone);
        if let Some(&existing_sid) = self.zone_locks.get(&lock_key)
            && let Some(existing) = self.sessions.get(&existing_sid)
            && existing.medic_id != medic_id
        {
            return Err(SessionRejectReason::TargetBusy);
        }

        // Release any previous session held by this medic before starting the new one.
        let _ = self.release_medic(medic_id);

        let sid = self.next_session_id.max(1);
        self.next_session_id = sid.wrapping_add(1).max(1);

        let session = ActiveSession {
            session_id: sid,
            medic_id,
            target,
            zone,
            wound_id,
            item,
            item_slot,
            mode,
            required_steps: required_steps.max(1),
            completed_steps: 0,
            shrapnel_extracted: false,
            started_at_s: now_s,
            last_step_time_s: now_s,
        };
        self.sessions.insert(sid, session);
        self.zone_locks.insert(lock_key, sid);
        Ok(session)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn commit_step(
        &mut self,
        session_id: u32,
        medic_id: u32,
        target_state: &mut PlayerMedicalState,
        step_kind: StepCommitKind,
        step_index: u8,
        param_u8: u8,
        now_s: f32,
    ) -> Result<SessionCommitOutcome, SessionRejectReason> {
        if !now_s.is_finite() {
            return Err(SessionRejectReason::InvalidItemOrTarget);
        }
        let Some(session) = self.sessions.get(&session_id).copied() else {
            return Err(SessionRejectReason::InvalidItemOrTarget);
        };
        if target_state.life_state == LifeState::Dead {
            let _ = self.remove_session(session_id);
            return Err(SessionRejectReason::TargetDead);
        }
        if session.medic_id != medic_id {
            return Err(SessionRejectReason::InvalidItemOrTarget);
        }

        let expected_index = session.completed_steps.saturating_add(1);
        if step_index != expected_index {
            return Err(SessionRejectReason::InvalidItemOrTarget);
        }

        let elapsed_since_last = now_s - session.last_step_time_s;
        let min_dwell = match session.mode {
            SessionMode::PlasterLightBleed => MIN_STEP_DWELL_PLASTER_S,
            SessionMode::IfakHealZone
            | SessionMode::IfakTorsoTamponade
            | SessionMode::IfakReviveDowned => MIN_STEP_DWELL_IFAK_TICK_S,
            SessionMode::BlisterOral | SessionMode::SyringeDose => MIN_STEP_DWELL_QUICK_DRUG_S,
            _ => MIN_STEP_DWELL_WRAP_S,
        };
        if elapsed_since_last + 1e-4 < min_dwell {
            return Err(SessionRejectReason::StepTooFast);
        }

        // Validate step_kind matches session mode & apply state changes.
        let mut consume_charges: u16 = 0;
        let mut mark_shrapnel_extracted = session.shrapnel_extracted;

        match session.mode {
            SessionMode::PlasterLightBleed => {
                if step_kind != StepCommitKind::Plaster {
                    return Err(SessionRejectReason::InvalidItemOrTarget);
                }
                let z = target_state.zone_mut(session.zone);
                if session.wound_id == 0 || z.remove_wound_by_id(session.wound_id).is_none() {
                    let _ = z.remove_first_wound_of_kind(WoundKind::LightBleed);
                }
                z.dressings_mask |= DRESS_PLASTER;
                consume_charges = 1;
            }
            SessionMode::BandageLightBleed => {
                if step_kind != StepCommitKind::BandageWrapStep {
                    return Err(SessionRejectReason::InvalidItemOrTarget);
                }
                if expected_index >= session.required_steps {
                    let z = target_state.zone_mut(session.zone);
                    if session.wound_id == 0 || z.remove_wound_by_id(session.wound_id).is_none() {
                        let _ = z.remove_first_wound_of_kind(WoundKind::LightBleed);
                    }
                    z.dressings_mask |= DRESS_BANDAGE;
                    consume_charges = 1;
                }
            }
            SessionMode::BandageTorsoTamponade => {
                if step_kind != StepCommitKind::TamponadeStep {
                    return Err(SessionRejectReason::InvalidItemOrTarget);
                }
                if expected_index >= session.required_steps {
                    let z = target_state.zone_mut(session.zone);
                    if session.wound_id == 0 || z.remove_wound_by_id(session.wound_id).is_none() {
                        let _ = z.remove_first_wound_of_kind(WoundKind::HeavyBleed);
                    }
                    z.dressings_mask |= DRESS_TAMPONADE;
                    consume_charges = 1;
                }
            }
            SessionMode::TourniquetLimb => {
                let is_final = expected_index >= session.required_steps;
                let expected_kind = if is_final {
                    StepCommitKind::TourniquetLock
                } else {
                    StepCommitKind::TourniquetTurn
                };
                if step_kind != expected_kind {
                    return Err(SessionRejectReason::InvalidItemOrTarget);
                }
                if is_final {
                    let z = target_state.zone_mut(session.zone);
                    if session.wound_id == 0 || z.remove_wound_by_id(session.wound_id).is_none() {
                        let _ = z.remove_first_wound_of_kind(WoundKind::HeavyBleed);
                    }
                    z.dressings_mask |= DRESS_TOURNIQUET;
                    consume_charges = 1;
                }
            }
            SessionMode::SplintFracture => {
                if step_kind != StepCommitKind::SplintStrap {
                    return Err(SessionRejectReason::InvalidItemOrTarget);
                }
                if expected_index >= session.required_steps {
                    let z = target_state.zone_mut(session.zone);
                    if session.wound_id == 0 || z.remove_wound_by_id(session.wound_id).is_none() {
                        let _ = z.remove_first_wound_of_kind(WoundKind::Fracture);
                    }
                    z.dressings_mask |= DRESS_SPLINT;
                    consume_charges = 1;
                }
            }
            SessionMode::IfakHealZone => {
                if step_kind != StepCommitKind::IfakTick {
                    return Err(SessionRejectReason::InvalidItemOrTarget);
                }
                let z = target_state.zone_mut(session.zone);
                let ceiling = z.healable_hp_ceiling();
                let before = z.hp;
                z.hp = (z.hp + IFAK_HEAL_PER_TICK).min(ceiling);
                let healed = (z.hp - before).max(0.0);
                let mut spent = healed.ceil() as u16;
                if z.has_wound(WoundKind::Burn) {
                    let _ = z.remove_first_wound_of_kind(WoundKind::Burn);
                    spent = spent.max(10);
                }
                // Reaching > 50% HP after tourniquet allows removing the tourniquet penalty.
                if (z.dressings_mask & DRESS_TOURNIQUET) != 0 && z.hp >= z.max_hp * 0.50 {
                    z.dressings_mask &= !DRESS_TOURNIQUET;
                    z.dressings_mask |= DRESS_BANDAGE;
                }
                consume_charges = spent.max(1);
            }
            SessionMode::IfakTorsoTamponade => {
                if step_kind != StepCommitKind::TamponadeStep
                    && step_kind != StepCommitKind::IfakTick
                {
                    return Err(SessionRejectReason::InvalidItemOrTarget);
                }
                if expected_index >= session.required_steps {
                    let z = target_state.zone_mut(session.zone);
                    let _ = z.remove_first_wound_of_kind(WoundKind::HeavyBleed);
                    z.dressings_mask |= DRESS_TAMPONADE;
                    consume_charges = IFAK_TAMPONADE_TOTAL_CHARGE;
                }
            }
            SessionMode::IfakReviveDowned => {
                if step_kind != StepCommitKind::IfakReviveTick {
                    return Err(SessionRejectReason::InvalidItemOrTarget);
                }
                if expected_index >= session.required_steps {
                    if !revive_downed_with_ifak(target_state, session.zone) {
                        return Err(SessionRejectReason::InvalidItemOrTarget);
                    }
                    consume_charges = IFAK_REVIVE_TOTAL_CHARGE;
                }
            }
            SessionMode::CmsShrapnelOnly => {
                if step_kind != StepCommitKind::CmsExtract {
                    return Err(SessionRejectReason::InvalidItemOrTarget);
                }
                let _ = target_state
                    .zone_mut(session.zone)
                    .remove_first_wound_of_kind(WoundKind::LodgedShrapnel);
                consume_charges = 1;
            }
            SessionMode::CmsSurgeryWithExtract => {
                if !session.shrapnel_extracted {
                    if step_kind != StepCommitKind::CmsExtract {
                        return Err(SessionRejectReason::InvalidItemOrTarget);
                    }
                    let extracted = target_state
                        .zone_mut(session.zone)
                        .remove_first_wound_of_kind(WoundKind::LodgedShrapnel)
                        .is_some();
                    mark_shrapnel_extracted = true;
                    // Charge the CMS kit use on extraction so aborting before stapling cannot extract shrapnel for free.
                    consume_charges = u16::from(extracted);
                } else {
                    if step_kind != StepCommitKind::CmsStaple {
                        return Err(SessionRejectReason::InvalidItemOrTarget);
                    }
                    if expected_index >= session.required_steps
                        && !target_state.zone_mut(session.zone).apply_cms_surgery()
                    {
                        return Err(SessionRejectReason::InvalidItemOrTarget);
                    }
                }
            }
            SessionMode::CmsSurgeryStapleOnly => {
                if step_kind != StepCommitKind::CmsStaple {
                    return Err(SessionRejectReason::InvalidItemOrTarget);
                }
                if expected_index >= session.required_steps {
                    if !target_state.zone_mut(session.zone).apply_cms_surgery() {
                        return Err(SessionRejectReason::InvalidItemOrTarget);
                    }
                    consume_charges = 1;
                }
            }
            SessionMode::BlisterOral => {
                if step_kind != StepCommitKind::BlisterTake {
                    return Err(SessionRejectReason::InvalidItemOrTarget);
                }
                let Some((pill_count, _)) = decode_blister_param(param_u8) else {
                    return Err(SessionRejectReason::InvalidItemOrTarget);
                };
                let drug = match session.item {
                    MedItemKind::AnalginBlister => BlisterDrug::Analgin,
                    MedItemKind::CharcoalBlister => BlisterDrug::Charcoal,
                    _ => return Err(SessionRejectReason::InvalidItemOrTarget),
                };
                apply_blister_pills(target_state, drug, pill_count);
                consume_charges = u16::from(pill_count);
            }
            SessionMode::SyringeDose => {
                if step_kind != StepCommitKind::SyringeInject
                    || !matches!(param_u8, 25 | 50 | 75 | 100)
                {
                    return Err(SessionRejectReason::InvalidItemOrTarget);
                }
                match session.item {
                    MedItemKind::AdrenalineSyringe => {
                        if matches!(target_state.life_state, LifeState::Downed { .. })
                            && param_u8 >= 50
                        {
                            let _ = revive_downed_with_adrenaline(target_state, param_u8);
                        } else {
                            apply_syringe_dose(target_state, SyringeDrug::Adrenaline, param_u8);
                        }
                    }
                    MedItemKind::MorphineSyringe => {
                        apply_syringe_dose(target_state, SyringeDrug::Morphine, param_u8);
                    }
                    _ => return Err(SessionRejectReason::InvalidItemOrTarget),
                }
                consume_charges = u16::from(param_u8);
            }
        }

        recompute_pain(target_state);
        target_state.recompute_modifiers();

        if expected_index >= session.required_steps {
            let _ = self.remove_session(session_id);
            Ok(SessionCommitOutcome::Completed { consume_charges })
        } else {
            if let Some(entry) = self.sessions.get_mut(&session_id) {
                entry.completed_steps = expected_index;
                entry.shrapnel_extracted = mark_shrapnel_extracted;
                entry.last_step_time_s = now_s;
            }
            Ok(SessionCommitOutcome::StepProgress {
                completed_steps: expected_index,
                required_steps: session.required_steps,
                consume_charges,
            })
        }
    }

    pub fn cancel_session(&mut self, session_id: u32, medic_id: u32) -> bool {
        if self
            .sessions
            .get(&session_id)
            .is_some_and(|s| s.medic_id == medic_id)
        {
            self.remove_session(session_id).is_some()
        } else {
            false
        }
    }

    /// Releases every active session owned by `medic_id` (e.g. on disconnect, sprint, damage, or vomit).
    pub fn release_medic(&mut self, medic_id: u32) -> Vec<u32> {
        let ids: Vec<u32> = self
            .sessions
            .values()
            .filter(|s| s.medic_id == medic_id)
            .map(|s| s.session_id)
            .collect();
        for &sid in &ids {
            let _ = self.remove_session(sid);
        }
        ids
    }

    /// Cancels every active session targeting `target` (e.g. when target dies mid-treatment).
    /// Returns `(session_id, medic_id)` pairs so the server can notify each medic.
    pub fn cancel_sessions_for_target(&mut self, target: TargetRef) -> Vec<(u32, u32)> {
        let wanted = ZoneLockTarget::from_target(target);
        let pairs: Vec<(u32, u32)> = self
            .sessions
            .values()
            .filter(|s| ZoneLockTarget::from_target(s.target) == wanted)
            .map(|s| (s.session_id, s.medic_id))
            .collect();
        for &(sid, _) in &pairs {
            let _ = self.remove_session(sid);
        }
        pairs
    }

    fn remove_session(&mut self, session_id: u32) -> Option<ActiveSession> {
        let removed = self.sessions.remove(&session_id)?;
        let lock_key = (ZoneLockTarget::from_target(removed.target), removed.zone);
        if self.zone_locks.get(&lock_key) == Some(&session_id) {
            self.zone_locks.remove(&lock_key);
        }
        Some(removed)
    }
}
