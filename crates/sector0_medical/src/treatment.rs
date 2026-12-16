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
const MIN_STEP_DWELL_QUICK_DRUG_S: f32 = 0.05;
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

/// The opaque stack identity includes the generation of its inventory entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeldMedicalItem {
    pub kind: MedItemKind,
    pub slot: u8,
    pub stack: u64,
    pub count: u8,
    pub charges: u16,
    pub cells: Option<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Hold {
    item: HeldMedicalItem,
    started_tick: u32,
    last_tick: u32,
    last_pulse: u16,
    desired_dose: Option<u8>,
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
    hold: Option<Hold>,
}

impl ActiveSession {
    /// Durations of the authored clips under assets/medical, in 20 Hz simulation ticks.
    /// Include the opening clip once and repeat only the interaction clip.
    pub fn duration_ticks(&self) -> u16 {
        let n = u16::from(self.required_steps.max(1));
        match self.mode {
            SessionMode::PlasterLightBleed => 11 + 13,
            SessionMode::BandageLightBleed | SessionMode::BandageTorsoTamponade => 13 + 12 * n,
            SessionMode::TourniquetLimb => 12 + 13 * (n - 1) + 9,
            SessionMode::SplintFracture => 12 + 11 * n,
            SessionMode::IfakHealZone
            | SessionMode::IfakTorsoTamponade
            | SessionMode::IfakReviveDowned => 10 + 18 * n,
            SessionMode::CmsShrapnelOnly | SessionMode::CmsSurgeryWithExtract => {
                11 + 15 + 5 * (n - 1)
            }
            SessionMode::CmsSurgeryStapleOnly => 11 + 5 * n,
            SessionMode::BlisterOral => 11 + 24,
            // 20% faster than original 58 ticks (2.90 s -> 2.30 s) for crisp combat self-injection.
            SessionMode::SyringeDose => 16 + 30,
        }
    }

    pub fn elapsed_ticks(&self, tick: u32) -> u16 {
        self.timed_treatment().map_or(0, |t| t.elapsed_ticks(tick))
    }

    pub fn timed_treatment(&self) -> Option<crate::body_pose::TimedTreatment> {
        self.hold.map(|h| crate::body_pose::TimedTreatment {
            started_tick: h.started_tick,
            duration_ticks: self.duration_ticks(),
            zone: self.zone,
            item: self.item,
            other: !self.target.is_self(),
        })
    }

    fn automatic_step(&self) -> StepCommitKind {
        match self.mode {
            SessionMode::PlasterLightBleed => StepCommitKind::Plaster,
            SessionMode::BandageLightBleed => StepCommitKind::BandageWrapStep,
            SessionMode::BandageTorsoTamponade | SessionMode::IfakTorsoTamponade => {
                StepCommitKind::TamponadeStep
            }
            SessionMode::TourniquetLimb if self.completed_steps + 1 == self.required_steps => {
                StepCommitKind::TourniquetLock
            }
            SessionMode::TourniquetLimb => StepCommitKind::TourniquetTurn,
            SessionMode::SplintFracture => StepCommitKind::SplintStrap,
            SessionMode::IfakHealZone => StepCommitKind::IfakTick,
            SessionMode::IfakReviveDowned => StepCommitKind::IfakReviveTick,
            SessionMode::CmsShrapnelOnly => StepCommitKind::CmsExtract,
            SessionMode::CmsSurgeryWithExtract if !self.shrapnel_extracted => {
                StepCommitKind::CmsExtract
            }
            SessionMode::CmsSurgeryStapleOnly | SessionMode::CmsSurgeryWithExtract => {
                StepCommitKind::CmsStaple
            }
            SessionMode::BlisterOral => StepCommitKind::BlisterTake,
            SessionMode::SyringeDose => StepCommitKind::SyringeInject,
        }
    }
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
            let shrapnel_count = z
                .iter_wounds()
                .filter(|w| w.kind == WoundKind::LodgedShrapnel)
                .count();
            // Extract extra shrapnel one shard at a time until at most one remains, so
            // CmsSurgeryWithExtract can remove the final shard before stapling the limb.
            if shrapnel_count > 1 || (z.hp > 0.0 && shrapnel_count >= 1) {
                return Ok((SessionMode::CmsShrapnelOnly, 1));
            }
            if z.hp > 0.0 {
                return Err(SessionRejectReason::InvalidItemOrTarget);
            }
            let sev = z
                .iter_wounds()
                .map(|w| w.severity_01)
                .fold(0.5_f32, f32::max);
            let staples = scale_steps(3, 5, sev, arm_speed_mult).min(5);
            if shrapnel_count == 1 {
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
            hold: None,
        };
        self.sessions.insert(sid, session);
        self.zone_locks.insert(lock_key, sid);
        Ok(session)
    }

    /// Pick one compatible wound (never silently retarget a running action).
    #[allow(clippy::too_many_arguments)]
    pub fn start_hold(
        &mut self,
        medic_id: u32,
        medic: &PlayerMedicalState,
        target: TargetRef,
        state: &PlayerMedicalState,
        preferred: Option<BodyZone>,
        item: HeldMedicalItem,
        cab: CabContext,
        tick: u32,
    ) -> Result<ActiveSession, SessionRejectReason> {
        self.start_hold_with_dose(medic_id, medic, target, state, preferred, item, cab, tick, None)
    }

    /// Pick one compatible wound with an optional player-dialed syringe dose (`25|50|75|100`).
    #[allow(clippy::too_many_arguments)]
    pub fn start_hold_with_dose(
        &mut self,
        medic_id: u32,
        medic: &PlayerMedicalState,
        target: TargetRef,
        state: &PlayerMedicalState,
        preferred: Option<BodyZone>,
        item: HeldMedicalItem,
        cab: CabContext,
        tick: u32,
        desired_dose: Option<u8>,
    ) -> Result<ActiveSession, SessionRejectReason> {
        use SessionRejectReason::*;
        if self.active_session_for_medic(medic_id).is_some() {
            return Err(TargetBusy);
        }
        if item.slot > 8
            || item.count == 0
            || item.charges == 0
            || item.cells == Some(0)
            || (item.kind.is_syringe() && item.charges < 25)
            || matches!(target, TargetRef::SelfPlayer(id) if id != medic_id)
            || matches!(target, TargetRef::AllyPlayer(id) if id == medic_id)
        {
            return Err(InvalidItemOrTarget);
        }
        let mut best = None;
        let mut reason = InvalidItemOrTarget;
        for zone in BodyZone::ALL {
            let z = state.zone(zone);
            let default_zone = if item.kind.is_syringe() {
                BodyZone::LeftArm
            } else {
                BodyZone::Head
            };
            let candidates = z
                .iter_wounds()
                .map(|w| w.wound_id)
                .chain(std::iter::once(0));
            for id in candidates {
                let Ok((mode, mut steps)) = classify_session_mode(
                    target,
                    state,
                    zone,
                    id,
                    item.kind,
                    medic.weapon_mods.med_procedure_speed_mult,
                ) else {
                    continue;
                };
                let (priority, kind) = match mode {
                    SessionMode::BandageTorsoTamponade
                    | SessionMode::IfakTorsoTamponade
                    | SessionMode::TourniquetLimb => (5, Some(WoundKind::HeavyBleed)),
                    SessionMode::IfakReviveDowned => (4, None),
                    SessionMode::BandageLightBleed | SessionMode::PlasterLightBleed => {
                        (3, Some(WoundKind::LightBleed))
                    }
                    SessionMode::SplintFracture => (2, Some(WoundKind::Fracture)),
                    SessionMode::CmsSurgeryWithExtract | SessionMode::CmsShrapnelOnly => {
                        (2, Some(WoundKind::LodgedShrapnel))
                    }
                    _ => (1, None),
                };
                let severity = if let Some(kind) = kind {
                    let Some(w) = z.find_wound(id).filter(|w| w.kind == kind) else {
                        continue;
                    };
                    w.severity_01
                } else {
                    if id != 0 {
                        continue;
                    }
                    if item.kind.is_blister() || item.kind.is_syringe() {
                        f32::from(zone == default_zone)
                    } else {
                        1. - z.hp / z.max_hp.max(1.)
                    }
                };
                if !severity.is_finite() || item.charges < required_min_charges(mode) {
                    continue;
                }
                if mode == SessionMode::IfakHealZone {
                    // A partially spent kit can still fund a whole number of
                    // treatment ticks. Never start an unaffordable first tick.
                    let mut preview = *z;
                    let mut budget = item.charges;
                    let mut funded = 0;
                    for _ in 0..steps {
                        let Some(remaining) = budget.checked_sub(apply_ifak_tick(&mut preview))
                        else {
                            break;
                        };
                        budget = remaining;
                        funded += 1;
                    }
                    if funded == 0 {
                        continue;
                    }
                    steps = funded;
                }
                if validate_cab_context(item.kind, zone, target, cab).is_err() {
                    reason = CabCramped;
                    continue;
                }
                if self
                    .zone_locks
                    .contains_key(&(ZoneLockTarget::from_target(target), zone))
                {
                    reason = TargetBusy;
                    continue;
                }
                let rank = (Some(zone) == preferred, priority, severity);
                if best.is_none_or(|(old, _, _, _)| rank > old) {
                    best = Some((rank, zone, id, steps));
                }
            }
        }
        let (_, zone, wound_id, steps) = best.ok_or(reason)?;
        let s = self.start_session(
            medic_id, medic, target, state, zone, wound_id, item.kind, item.slot, cab, 0.,
        )?;
        let active = self
            .sessions
            .get_mut(&s.session_id)
            .ok_or(InvalidItemOrTarget)?;
        active.required_steps = steps;
        let sanitized_dose = desired_dose.filter(|d| matches!(d, 25 | 50 | 75 | 100));
        active.hold = Some(Hold {
            item,
            started_tick: tick,
            last_tick: tick,
            last_pulse: 0,
            desired_dose: sanitized_dose,
        });
        Ok(*active)
    }

    /// Run once per server tick. A fresh numbered input sample is required at the
    /// finish line. A duplicate, a stalled connection or a late cancel cannot charge.
    /// The caller publishes the staged target only if its inventory debit succeeds.
    #[allow(clippy::too_many_arguments)]
    pub fn advance_hold(
        &mut self,
        sid: u32,
        medic_id: u32,
        medic: &PlayerMedicalState,
        state: &mut PlayerMedicalState,
        item: HeldMedicalItem,
        cab: CabContext,
        tick: u32,
        pulse: Option<u16>,
    ) -> Result<Option<u16>, SessionRejectReason> {
        use SessionRejectReason::InvalidItemOrTarget;
        let session = self
            .sessions
            .get_mut(&sid)
            .filter(|s| s.medic_id == medic_id)
            .ok_or(InvalidItemOrTarget)?;
        let duration = session.duration_ticks();
        let hold = session.hold.as_mut().ok_or(InvalidItemOrTarget)?;
        let mode = classify_session_mode(
            session.target,
            state,
            session.zone,
            session.wound_id,
            item.kind,
            medic.weapon_mods.med_procedure_speed_mult,
        );
        if hold.item != item
            || medic.life_state != LifeState::Alive
            || tick.wrapping_sub(hold.last_tick) > 12
            || validate_cab_context(item.kind, session.zone, session.target, cab).is_err()
            || (session.wound_id != 0
                && state
                    .zone(session.zone)
                    .find_wound(session.wound_id)
                    .is_none())
            || !matches!(mode, Ok((current, _)) if current == session.mode)
        {
            self.remove_session(sid);
            return Err(InvalidItemOrTarget);
        }
        let Some(pulse) = pulse.filter(|&p| p > hold.last_pulse) else {
            return Ok(None);
        };
        hold.last_pulse = pulse;
        hold.last_tick = tick;
        if tick.wrapping_sub(hold.started_tick) < u32::from(duration) {
            return Ok(None);
        }
        let mut session = self.remove_session(sid).ok_or(InvalidItemOrTarget)?;
        let mut staged = state.clone();
        let mut cost = 0u16;
        let desired_dose = session.hold.and_then(|h| h.desired_dose);
        let param = if item.kind.is_syringe() {
            let requested = desired_dose.unwrap_or(50);
            let max_step = ((item.charges / 25) * 25).min(100) as u8;
            requested.min(max_step).max(25)
        } else {
            1
        };
        while session.completed_steps < session.required_steps {
            let (debit, extracted) =
                apply_step(&session, &mut staged, session.automatic_step(), param)?;
            cost = cost.checked_add(debit).ok_or(InvalidItemOrTarget)?;
            if cost > item.charges {
                return Err(InvalidItemOrTarget);
            }
            session.shrapnel_extracted = extracted;
            session.completed_steps += 1;
        }
        if cost == 0 {
            return Err(InvalidItemOrTarget);
        }
        *state = staged;
        Ok(Some(cost))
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
        if session.hold.is_some() || session.medic_id != medic_id {
            return Err(SessionRejectReason::InvalidItemOrTarget);
        }
        if target_state.life_state == LifeState::Dead {
            let _ = self.remove_session(session_id);
            return Err(SessionRejectReason::TargetDead);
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

        let (consume_charges, mark_shrapnel_extracted) =
            apply_step(&session, target_state, step_kind, param_u8)?;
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

fn apply_ifak_tick(z: &mut crate::ZoneHealth) -> u16 {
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
    spent.max(1)
}

fn remove_selected_wound(
    session: &ActiveSession,
    z: &mut crate::ZoneHealth,
    kind: WoundKind,
) -> Result<(), SessionRejectReason> {
    let found = if z
        .find_wound(session.wound_id)
        .is_some_and(|w| w.kind == kind)
    {
        z.remove_wound_by_id(session.wound_id)
    } else if session.hold.is_none() {
        z.remove_first_wound_of_kind(kind)
    } else {
        None
    };
    found
        .map(|_| ())
        .ok_or(SessionRejectReason::InvalidItemOrTarget)
}

fn apply_step(
    session: &ActiveSession,
    target_state: &mut PlayerMedicalState,
    step_kind: StepCommitKind,
    param_u8: u8,
) -> Result<(u16, bool), SessionRejectReason> {
    let expected_index = session.completed_steps.saturating_add(1);
    // Validate step_kind matches session mode & apply state changes.
    let mut consume_charges: u16 = 0;
    let mut mark_shrapnel_extracted = session.shrapnel_extracted;

    match session.mode {
        SessionMode::PlasterLightBleed => {
            if step_kind != StepCommitKind::Plaster {
                return Err(SessionRejectReason::InvalidItemOrTarget);
            }
            let z = target_state.zone_mut(session.zone);
            remove_selected_wound(session, z, WoundKind::LightBleed)?;
            z.dressings_mask |= DRESS_PLASTER;
            consume_charges = 1;
        }
        SessionMode::BandageLightBleed => {
            if step_kind != StepCommitKind::BandageWrapStep {
                return Err(SessionRejectReason::InvalidItemOrTarget);
            }
            if expected_index >= session.required_steps {
                let z = target_state.zone_mut(session.zone);
                remove_selected_wound(session, z, WoundKind::LightBleed)?;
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
                remove_selected_wound(session, z, WoundKind::HeavyBleed)?;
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
                remove_selected_wound(session, z, WoundKind::HeavyBleed)?;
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
                remove_selected_wound(session, z, WoundKind::Fracture)?;
                z.dressings_mask |= DRESS_SPLINT;
                consume_charges = 1;
            }
        }
        SessionMode::IfakHealZone => {
            if step_kind != StepCommitKind::IfakTick {
                return Err(SessionRejectReason::InvalidItemOrTarget);
            }
            let z = target_state.zone_mut(session.zone);
            consume_charges = apply_ifak_tick(z);
        }
        SessionMode::IfakTorsoTamponade => {
            if step_kind != StepCommitKind::TamponadeStep && step_kind != StepCommitKind::IfakTick {
                return Err(SessionRejectReason::InvalidItemOrTarget);
            }
            if expected_index >= session.required_steps {
                let z = target_state.zone_mut(session.zone);
                remove_selected_wound(session, z, WoundKind::HeavyBleed)?;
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
            remove_selected_wound(
                session,
                target_state.zone_mut(session.zone),
                WoundKind::LodgedShrapnel,
            )?;
            consume_charges = 1;
        }
        SessionMode::CmsSurgeryWithExtract => {
            if !session.shrapnel_extracted {
                if step_kind != StepCommitKind::CmsExtract {
                    return Err(SessionRejectReason::InvalidItemOrTarget);
                }
                remove_selected_wound(
                    session,
                    target_state.zone_mut(session.zone),
                    WoundKind::LodgedShrapnel,
                )?;
                mark_shrapnel_extracted = true;
                // Charge the CMS kit use on extraction so aborting before stapling cannot extract shrapnel for free.
                consume_charges = 1;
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
            if step_kind != StepCommitKind::SyringeInject || !matches!(param_u8, 25 | 50 | 75 | 100)
            {
                return Err(SessionRejectReason::InvalidItemOrTarget);
            }
            match session.item {
                MedItemKind::AdrenalineSyringe => {
                    if matches!(target_state.life_state, LifeState::Downed { .. }) && param_u8 >= 50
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

    Ok((consume_charges, mark_shrapnel_extracted))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zones::{DRESS_STAPLES, WoundInstance};

    fn add_shrapnel(state: &mut PlayerMedicalState, zone: BodyZone, sev: f32) -> u8 {
        let id = state.alloc_wound_id();
        state.zone_mut(zone).add_wound(WoundInstance {
            wound_id: id,
            kind: WoundKind::LodgedShrapnel,
            severity_01: sev,
            surface_side: 0,
            surface_u: 0.5,
            surface_v: 0.5,
        });
        id
    }

    #[test]
    fn cms_on_blacked_limb_with_two_shrapnel_extracts_then_repairs_without_reject() {
        let medic = PlayerMedicalState::default();
        let mut target = PlayerMedicalState::default();
        let zone = BodyZone::RightArm;
        target.zone_mut(zone).hp = 0.0;
        let shard1 = add_shrapnel(&mut target, zone, 0.55);
        let shard2 = add_shrapnel(&mut target, zone, 0.80);

        // With 2 lodged shrapnel on a 0 HP limb, classify_session_mode extracts 1 shard first.
        assert_eq!(
            classify_session_mode(
                TargetRef::SelfPlayer(1),
                &target,
                zone,
                shard1,
                MedItemKind::CmsKit,
                1.0,
            ),
            Ok((SessionMode::CmsShrapnelOnly, 1))
        );

        let mut ledger = TreatmentLedger::new();
        let first = ledger
            .start_session(
                1,
                &medic,
                TargetRef::SelfPlayer(1),
                &target,
                zone,
                shard1,
                MedItemKind::CmsKit,
                0,
                CabContext::OnFoot,
                0.0,
            )
            .expect("first CMS pass must extract extra shrapnel");
        assert_eq!(first.mode, SessionMode::CmsShrapnelOnly);
        assert_eq!(first.required_steps, 1);

        let first_done = ledger
            .commit_step(
                first.session_id,
                1,
                &mut target,
                StepCommitKind::CmsExtract,
                1,
                0,
                0.5,
            )
            .expect("extracting first shard must succeed");
        assert_eq!(
            first_done,
            SessionCommitOutcome::Completed { consume_charges: 1 }
        );
        assert!(target.zone(zone).find_wound(shard1).is_none());
        assert!(target.zone(zone).find_wound(shard2).is_some());
        assert_eq!(target.zone(zone).hp, 0.0);

        // With 1 shard remaining on the 0 HP limb, CMS runs extract + staple surgery cleanly.
        let (mode2, steps2) = classify_session_mode(
            TargetRef::SelfPlayer(1),
            &target,
            zone,
            shard2,
            MedItemKind::CmsKit,
            1.0,
        )
        .expect("second CMS classification must succeed");
        assert_eq!(mode2, SessionMode::CmsSurgeryWithExtract);
        assert!(steps2 >= 4);

        let second = ledger
            .start_session(
                1,
                &medic,
                TargetRef::SelfPlayer(1),
                &target,
                zone,
                shard2,
                MedItemKind::CmsKit,
                0,
                CabContext::OnFoot,
                1.0,
            )
            .expect("second CMS pass must start surgery with extract");
        assert_eq!(second.mode, SessionMode::CmsSurgeryWithExtract);

        let mut now = 1.5_f32;
        let extract_step = ledger
            .commit_step(
                second.session_id,
                1,
                &mut target,
                StepCommitKind::CmsExtract,
                1,
                0,
                now,
            )
            .expect("final shard extraction must succeed");
        assert!(matches!(
            extract_step,
            SessionCommitOutcome::StepProgress {
                consume_charges: 1,
                ..
            }
        ));

        let mut completed = false;
        for step in 2..=second.required_steps {
            now += 0.5;
            let out = ledger
                .commit_step(
                    second.session_id,
                    1,
                    &mut target,
                    StepCommitKind::CmsStaple,
                    step,
                    0,
                    now,
                )
                .expect("stapling blacked limb after final extract must succeed");
            if matches!(out, SessionCommitOutcome::Completed { .. }) {
                completed = true;
            }
        }
        assert!(completed);
        assert!(!target.zone(zone).has_wound(WoundKind::LodgedShrapnel));
        assert!((target.zone(zone).hp - 1.0).abs() < 1e-3);
        assert_ne!(target.zone(zone).dressings_mask & DRESS_STAPLES, 0);
    }

    #[test]
    fn cms_hold_on_blacked_limb_with_two_shrapnel_completes_across_two_holds() {
        let medic = PlayerMedicalState::default();
        let mut target = PlayerMedicalState::default();
        let zone = BodyZone::LeftLeg;
        target.zone_mut(zone).hp = 0.0;
        let _s1 = add_shrapnel(&mut target, zone, 0.45);
        let _s2 = add_shrapnel(&mut target, zone, 0.85);

        let mut ledger = TreatmentLedger::new();
        let cms = HeldMedicalItem {
            kind: MedItemKind::CmsKit,
            slot: 0,
            stack: 7,
            count: 1,
            charges: 5,
            cells: None,
        };

        // Hold 1: extracts highest-severity shard without InvalidItemOrTarget.
        let h1 = ledger
            .start_hold(
                1,
                &medic,
                TargetRef::SelfPlayer(1),
                &target,
                Some(zone),
                cms,
                CabContext::OnFoot,
                10,
            )
            .expect("hold 1 must start");
        assert_eq!(h1.mode, SessionMode::CmsShrapnelOnly);
        let dur1 = h1.duration_ticks();
        for t in 1..=dur1 {
            let res = ledger
                .advance_hold(
                    h1.session_id,
                    1,
                    &medic,
                    &mut target,
                    cms,
                    CabContext::OnFoot,
                    10 + u32::from(t),
                    Some(t),
                )
                .expect("hold 1 tick must succeed");
            if t == dur1 {
                assert_eq!(res, Some(1));
            }
        }
        assert_eq!(
            target
                .zone(zone)
                .iter_wounds()
                .filter(|w| w.kind == WoundKind::LodgedShrapnel)
                .count(),
            1
        );
        assert_eq!(target.zone(zone).hp, 0.0);

        // Hold 2: extracts remaining shard and completes CMS surgery cleanly.
        let cms2 = HeldMedicalItem { charges: 4, ..cms };
        let h2 = ledger
            .start_hold(
                1,
                &medic,
                TargetRef::SelfPlayer(1),
                &target,
                Some(zone),
                cms2,
                CabContext::OnFoot,
                100,
            )
            .expect("hold 2 must start");
        assert_eq!(h2.mode, SessionMode::CmsSurgeryWithExtract);
        let dur2 = h2.duration_ticks();
        for t in 1..=dur2 {
            let res = ledger
                .advance_hold(
                    h2.session_id,
                    1,
                    &medic,
                    &mut target,
                    cms2,
                    CabContext::OnFoot,
                    100 + u32::from(t),
                    Some(t),
                )
                .expect("hold 2 tick must succeed");
            if t == dur2 {
                assert_eq!(res, Some(1));
            }
        }
        assert!(!target.zone(zone).has_wound(WoundKind::LodgedShrapnel));
        assert!((target.zone(zone).hp - 1.0).abs() < 1e-3);
        assert_ne!(target.zone(zone).dressings_mask & DRESS_STAPLES, 0);
    }
}
