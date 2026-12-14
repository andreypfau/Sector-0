use crate::metabolism::MetabolismState;

/// Maximum number of simultaneous localized wound instances tracked per body zone.
pub const MAX_WOUNDS_PER_ZONE: usize = 4;

/// Dressing / applied-treatment overlay bitflags carried on each `ZoneHealth`.
pub const DRESS_PLASTER: u8 = 1 << 0;
pub const DRESS_BANDAGE: u8 = 1 << 1;
pub const DRESS_TOURNIQUET: u8 = 1 << 2;
pub const DRESS_SPLINT: u8 = 1 << 3;
pub const DRESS_STAPLES: u8 = 1 << 4;
pub const DRESS_TAMPONADE: u8 = 1 << 5;

/// Tarkov-inspired 7 localized player body zones.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BodyZone {
    Head,
    Thorax,
    Stomach,
    LeftArm,
    RightArm,
    LeftLeg,
    RightLeg,
}

impl BodyZone {
    /// Canonical order matching `PlayerMedicalState::zones`.
    pub const ALL: [Self; 7] = [
        Self::Head,
        Self::Thorax,
        Self::Stomach,
        Self::LeftArm,
        Self::RightArm,
        Self::LeftLeg,
        Self::RightLeg,
    ];

    pub const fn wire_index(self) -> u8 {
        match self {
            Self::Head => 0,
            Self::Thorax => 1,
            Self::Stomach => 2,
            Self::LeftArm => 3,
            Self::RightArm => 4,
            Self::LeftLeg => 5,
            Self::RightLeg => 6,
        }
    }

    pub const fn bit(self) -> u8 {
        1u8 << self.wire_index()
    }

    /// Default Tarkov-inspired max HP for each zone (total = 440.0).
    pub const fn default_max_hp(self) -> f32 {
        match self {
            Self::Head => 35.0,
            Self::Thorax => 85.0,
            Self::Stomach => 70.0,
            Self::LeftArm | Self::RightArm => 60.0,
            Self::LeftLeg | Self::RightLeg => 65.0,
        }
    }

    pub const fn is_vital(self) -> bool {
        matches!(self, Self::Head | Self::Thorax)
    }

    pub const fn is_limb(self) -> bool {
        matches!(
            self,
            Self::LeftArm | Self::RightArm | Self::LeftLeg | Self::RightLeg
        )
    }

    pub const fn is_arm(self) -> bool {
        matches!(self, Self::LeftArm | Self::RightArm)
    }

    pub const fn is_leg(self) -> bool {
        matches!(self, Self::LeftLeg | Self::RightLeg)
    }

    /// Tarkov-style damage overflow multiplier when hitting an already `0 HP` non-vital zone.
    pub const fn blackout_overflow_mult(self) -> f32 {
        match self {
            Self::Stomach => 1.50,
            Self::LeftArm | Self::RightArm | Self::LeftLeg | Self::RightLeg => 0.70,
            Self::Head | Self::Thorax => 1.0,
        }
    }
}

/// Specific wound pathology attached to a localized surface point on a body zone.
#[repr(u8)]
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WoundKind {
    LightBleed = 0,
    HeavyBleed = 1,
    Fracture = 2,
    LodgedShrapnel = 3,
    Burn = 4,
}

/// A single visible and treatable wound instance on a body zone.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
pub struct WoundInstance {
    pub wound_id: u8,
    pub kind: WoundKind,
    pub severity_01: f32,
    /// Surface face on the 3D limb/torso: `0=Front, 1=Back, 2=Outer, 3=Inner`.
    pub surface_side: u8,
    /// Normalized width coordinate in `[0.15, 0.85]`.
    pub surface_u: f32,
    /// Normalized height coordinate in `[0.15, 0.85]`.
    pub surface_v: f32,
}

/// Tarkov-style limping posture derived from leg fractures / blackouts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LimpMode {
    #[default]
    None,
    SingleLeg {
        left_injured: bool,
    },
    BothLegs,
}

impl LimpMode {
    pub const fn wire_tag(self) -> u8 {
        match self {
            Self::None => 0,
            Self::SingleLeg { left_injured: true } => 1,
            Self::SingleLeg {
                left_injured: false,
            } => 2,
            Self::BothLegs => 3,
        }
    }
}

/// Weapon & procedure handling modifiers derived from arm injuries and physiology.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeaponHandlingModifiers {
    pub aim_sway_mult: f32,
    pub recoil_mult: f32,
    pub ads_speed_mult: f32,
    pub reload_speed_mult: f32,
    pub med_procedure_speed_mult: f32,
    pub left_arm_impaired: bool,
    pub right_arm_impaired: bool,
}

impl Default for WeaponHandlingModifiers {
    fn default() -> Self {
        Self::new()
    }
}

impl WeaponHandlingModifiers {
    pub const fn new() -> Self {
        Self {
            aim_sway_mult: 1.0,
            recoil_mult: 1.0,
            ads_speed_mult: 1.0,
            reload_speed_mult: 1.0,
            med_procedure_speed_mult: 1.0,
            left_arm_impaired: false,
            right_arm_impaired: false,
        }
    }
}

/// Runtime health, surgical cap, dressings, and up to 4 localized wounds for a single body zone.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
pub struct ZoneHealth {
    pub zone: BodyZone,
    pub hp: f32,
    /// Current surgical max-HP cap (starts at `base_max_hp`, degraded by CMS surgery).
    pub max_hp: f32,
    pub base_max_hp: f32,
    pub fractured: bool,
    pub bleeding: bool,
    pub dressings_mask: u8,
    pub wounds: [Option<WoundInstance>; MAX_WOUNDS_PER_ZONE],
}

impl ZoneHealth {
    pub const fn new(zone: BodyZone) -> Self {
        let base_max_hp = zone.default_max_hp();
        Self {
            zone,
            hp: base_max_hp,
            max_hp: base_max_hp,
            base_max_hp,
            fractured: false,
            bleeding: false,
            dressings_mask: 0,
            wounds: [None; MAX_WOUNDS_PER_ZONE],
        }
    }

    pub fn wound_count(&self) -> usize {
        self.wounds.iter().filter(|w| w.is_some()).count()
    }

    pub fn iter_wounds(&self) -> impl Iterator<Item = &WoundInstance> {
        self.wounds.iter().flatten()
    }

    pub fn has_wound(&self, kind: WoundKind) -> bool {
        self.wounds.iter().flatten().any(|wound| wound.kind == kind)
    }

    pub fn find_wound(&self, wound_id: u8) -> Option<&WoundInstance> {
        self.wounds
            .iter()
            .flatten()
            .find(|wound| wound.wound_id == wound_id)
    }

    pub fn sync_legacy_flags(&mut self) {
        self.bleeding =
            self.has_wound(WoundKind::LightBleed) || self.has_wound(WoundKind::HeavyBleed);
        self.fractured = self.has_wound(WoundKind::Fracture);
    }

    /// Adds or merges a wound instance within the `MAX_WOUNDS_PER_ZONE` cap.
    pub fn add_wound(&mut self, incoming: WoundInstance) {
        let clamped_sev = if incoming.severity_01.is_finite() {
            incoming.severity_01.clamp(0.15, 1.0)
        } else {
            0.25
        };
        let normalized = WoundInstance {
            wound_id: incoming.wound_id.max(1),
            kind: incoming.kind,
            severity_01: clamped_sev,
            surface_side: incoming.surface_side.min(3),
            surface_u: if incoming.surface_u.is_finite() {
                incoming.surface_u.clamp(0.15, 0.85)
            } else {
                0.5
            },
            surface_v: if incoming.surface_v.is_finite() {
                incoming.surface_v.clamp(0.15, 0.85)
            } else {
                0.5
            },
        };

        // Accumulate Burn or upgrade duplicate Fracture in place to avoid clutter.
        for existing in self.wounds.iter_mut().flatten() {
            if existing.kind == WoundKind::Burn && normalized.kind == WoundKind::Burn {
                existing.severity_01 = (existing.severity_01 + normalized.severity_01).min(1.0);
                self.sync_legacy_flags();
                return;
            }
            if existing.kind == WoundKind::Fracture && normalized.kind == WoundKind::Fracture {
                existing.severity_01 = existing.severity_01.max(normalized.severity_01);
                self.sync_legacy_flags();
                return;
            }
        }

        // Put into first free slot.
        for slot in &mut self.wounds {
            if slot.is_none() {
                *slot = Some(normalized);
                self.sync_legacy_flags();
                return;
            }
        }

        // All 4 slots full: replace the lowest-severity non-heavy wound.
        let mut replace_idx = 0usize;
        let mut lowest_score = f32::INFINITY;
        for (idx, slot) in self.wounds.iter().enumerate() {
            if let Some(w) = slot {
                let priority_bonus = if w.kind == WoundKind::HeavyBleed {
                    2.0
                } else if w.kind == WoundKind::Fracture {
                    1.0
                } else {
                    0.0
                };
                let score = w.severity_01 + priority_bonus;
                if score < lowest_score {
                    lowest_score = score;
                    replace_idx = idx;
                }
            }
        }
        if let Some(slot) = self.wounds.get_mut(replace_idx) {
            *slot = Some(normalized);
        }
        self.sync_legacy_flags();
    }

    pub fn remove_wound_by_id(&mut self, wound_id: u8) -> Option<WoundInstance> {
        for slot in &mut self.wounds {
            if let Some(w) = *slot
                && w.wound_id == wound_id
            {
                *slot = None;
                self.sync_legacy_flags();
                return Some(w);
            }
        }
        None
    }

    pub fn remove_first_wound_of_kind(&mut self, kind: WoundKind) -> Option<WoundInstance> {
        for slot in &mut self.wounds {
            if let Some(w) = *slot
                && w.kind == kind
            {
                *slot = None;
                self.sync_legacy_flags();
                return Some(w);
            }
        }
        None
    }

    /// Maximum HP currently reachable with `ifak_medkit` (capped at `75% max_hp` while shrapnel is lodged).
    pub fn healable_hp_ceiling(&self) -> f32 {
        if self.has_wound(WoundKind::LodgedShrapnel) {
            self.max_hp * 0.75
        } else {
            self.max_hp
        }
    }

    /// Applies CMS surgical restoration to a `0 HP` non-vital zone, permanently degrading `max_hp`.
    pub fn apply_cms_surgery(&mut self) -> bool {
        if self.zone.is_vital() || self.hp > 0.0 || self.has_wound(WoundKind::LodgedShrapnel) {
            return false;
        }
        let min_cap = self.base_max_hp * 0.35;
        let factor = if (self.max_hp - self.base_max_hp).abs() < 1e-3 {
            0.65
        } else {
            0.80
        };
        self.max_hp = (self.max_hp * factor).max(min_cap);
        self.hp = 1.0_f32.min(self.max_hp);
        self.dressings_mask |= DRESS_STAPLES;
        true
    }
}

/// High-level player life state.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
pub enum LifeState {
    Alive,
    Downed { bleedout_s: f32 },
    Dead,
}

/// Ragdoll dismemberment severity emitted upon death or post-mortem trauma.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DismembermentKind {
    IntactRagdoll,
    ZoneDestroyed(BodyZone),
    FullBlastScatter,
    Crushed,
}

/// Complete 7-zone medical state for a player or `RagdollNpc`.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayerMedicalState {
    pub zones: [ZoneHealth; 7],
    pub life_state: LifeState,
    pub movement_speed_mult: f32,
    pub aim_sway_mult: f32,
    pub limp_mode: LimpMode,
    pub weapon_mods: WeaponHandlingModifiers,
    pub next_wound_id: u8,
    pub pain_shock_01: f32,
    /// Temporary sprint-on-blacked-leg accumulator (triggers every `0.75 s`).
    pub sprint_trauma_accum_s: f32,
    /// Bitmask of `BodyZone::bit()` values that have already caused a knockout (`Alive -> Downed`) in this life.
    /// Persists across revivals; a 2nd knockout in any previously knocked-out zone is immediately fatal (`Dead`).
    pub prior_knockout_zones_mask: u8,
    pub meta: MetabolismState,
}

impl PlayerMedicalState {
    pub const fn new() -> Self {
        Self {
            zones: [
                ZoneHealth::new(BodyZone::Head),
                ZoneHealth::new(BodyZone::Thorax),
                ZoneHealth::new(BodyZone::Stomach),
                ZoneHealth::new(BodyZone::LeftArm),
                ZoneHealth::new(BodyZone::RightArm),
                ZoneHealth::new(BodyZone::LeftLeg),
                ZoneHealth::new(BodyZone::RightLeg),
            ],
            life_state: LifeState::Alive,
            movement_speed_mult: 1.0,
            aim_sway_mult: 1.0,
            limp_mode: LimpMode::None,
            weapon_mods: WeaponHandlingModifiers::new(),
            next_wound_id: 1,
            pain_shock_01: 0.0,
            sprint_trauma_accum_s: 0.0,
            prior_knockout_zones_mask: 0,
            meta: MetabolismState::new(),
        }
    }

    pub fn alloc_wound_id(&mut self) -> u8 {
        let id = self.next_wound_id.max(1);
        self.next_wound_id = id.wrapping_add(1).max(1);
        id
    }

    pub fn zone(&self, zone: BodyZone) -> &ZoneHealth {
        let [
            head,
            thorax,
            stomach,
            left_arm,
            right_arm,
            left_leg,
            right_leg,
        ] = &self.zones;
        match zone {
            BodyZone::Head => head,
            BodyZone::Thorax => thorax,
            BodyZone::Stomach => stomach,
            BodyZone::LeftArm => left_arm,
            BodyZone::RightArm => right_arm,
            BodyZone::LeftLeg => left_leg,
            BodyZone::RightLeg => right_leg,
        }
    }

    pub fn zone_mut(&mut self, zone: BodyZone) -> &mut ZoneHealth {
        let [
            head,
            thorax,
            stomach,
            left_arm,
            right_arm,
            left_leg,
            right_leg,
        ] = &mut self.zones;
        match zone {
            BodyZone::Head => head,
            BodyZone::Thorax => thorax,
            BodyZone::Stomach => stomach,
            BodyZone::LeftArm => left_arm,
            BodyZone::RightArm => right_arm,
            BodyZone::LeftLeg => left_leg,
            BodyZone::RightLeg => right_leg,
        }
    }

    pub fn total_hp(&self) -> f32 {
        self.zones.iter().map(|z| z.hp.max(0.0)).sum()
    }

    pub fn total_base_max_hp(&self) -> f32 {
        self.zones.iter().map(|z| z.base_max_hp.max(0.0)).sum()
    }

    pub fn any_bleeding(&self) -> bool {
        self.zones.iter().any(|z| z.bleeding)
    }

    pub fn any_heavy_bleeding(&self) -> bool {
        self.zones
            .iter()
            .any(|z| z.has_wound(WoundKind::HeavyBleed))
    }

    /// Recomputes `limp_mode`, `movement_speed_mult`, `aim_sway_mult`, and `weapon_mods`.
    /// Callers with active pharmacology can pass `(painkiller_strength, adrenaline_active, energy_zero)`.
    pub fn recompute_modifiers_with_context(
        &mut self,
        painkiller_strength: f32,
        adrenaline_active: bool,
        adrenaline_comedown: bool,
        energy_ratio: f32,
    ) {
        for z in &mut self.zones {
            z.sync_legacy_flags();
        }

        match self.life_state {
            LifeState::Dead => {
                self.movement_speed_mult = 0.0;
                self.aim_sway_mult = 0.0;
                self.limp_mode = LimpMode::None;
                self.weapon_mods = WeaponHandlingModifiers::new();
                return;
            }
            LifeState::Downed { .. } => {
                self.movement_speed_mult = 0.15;
                self.aim_sway_mult = 2.5;
                self.limp_mode = LimpMode::None;
                self.weapon_mods = WeaponHandlingModifiers {
                    aim_sway_mult: 2.5,
                    recoil_mult: 2.1,
                    ads_speed_mult: 0.45,
                    reload_speed_mult: 0.48,
                    med_procedure_speed_mult: 0.0,
                    left_arm_impaired: true,
                    right_arm_impaired: true,
                };
                return;
            }
            LifeState::Alive => {}
        }

        let left_leg = *self.zone(BodyZone::LeftLeg);
        let right_leg = *self.zone(BodyZone::RightLeg);
        let left_leg_broken = left_leg.hp <= 0.0 || left_leg.fractured;
        let right_leg_broken = right_leg.hp <= 0.0 || right_leg.fractured;
        let strong_pk = painkiller_strength >= 0.70 || adrenaline_active;

        self.limp_mode = if left_leg_broken && right_leg_broken {
            if strong_pk && left_leg.hp > 0.0 && right_leg.hp > 0.0 {
                LimpMode::None
            } else {
                LimpMode::BothLegs
            }
        } else if left_leg_broken {
            if strong_pk && left_leg.hp > 0.0 {
                LimpMode::None
            } else {
                LimpMode::SingleLeg { left_injured: true }
            }
        } else if right_leg_broken {
            if strong_pk && right_leg.hp > 0.0 {
                LimpMode::None
            } else {
                LimpMode::SingleLeg {
                    left_injured: false,
                }
            }
        } else {
            LimpMode::None
        };

        let mut speed = match self.limp_mode {
            LimpMode::BothLegs => 0.32_f32,
            LimpMode::SingleLeg { .. } => 0.55_f32,
            LimpMode::None => {
                // Mild speed dip only when legs are wounded (<100% HP) without fracture/blackout.
                let mut s = 1.0_f32;
                for leg in [left_leg, right_leg] {
                    let ratio = if leg.max_hp > 0.0 {
                        (leg.hp / leg.max_hp).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    if ratio < 1.0 {
                        s *= 1.0 - 0.12 * (1.0 - ratio);
                    }
                }
                s
            }
        };

        if self.zone(BodyZone::Stomach).hp <= 0.0 {
            speed *= 0.85;
        }

        let mut tourniquet_legs = false;
        let mut tourniquet_arms = false;
        let mut any_bleeding = false;
        for z in &self.zones {
            if z.bleeding {
                any_bleeding = true;
            }
            if (z.dressings_mask & DRESS_TOURNIQUET) != 0 {
                if z.zone.is_leg() {
                    tourniquet_legs = true;
                } else if z.zone.is_arm() {
                    tourniquet_arms = true;
                }
            }
        }
        if tourniquet_legs {
            speed *= 0.92;
        }

        if adrenaline_active {
            speed *= 1.18;
        } else if adrenaline_comedown {
            speed *= 0.88;
        }
        if energy_ratio <= 0.0 {
            speed *= 0.72;
        } else if energy_ratio < 0.20 {
            speed *= 0.85;
        }

        let left_arm = self.zone(BodyZone::LeftArm);
        let right_arm = self.zone(BodyZone::RightArm);
        let left_arm_imp = left_arm.hp <= 0.0 || left_arm.fractured;
        let right_arm_imp = right_arm.hp <= 0.0 || right_arm.fractured;
        let impaired_arms = usize::from(left_arm_imp) + usize::from(right_arm_imp);

        let mut sway = match impaired_arms {
            0 => 1.0_f32,
            1 => 2.25_f32,
            _ => 3.80_f32,
        };
        for z in [left_arm, right_arm] {
            if z.hp > 0.0 && !z.fractured && z.max_hp > 0.0 {
                let ratio = (z.hp / z.max_hp).clamp(0.0, 1.0);
                sway += 0.35 * (1.0 - ratio);
            }
        }
        for z in [self.zone(BodyZone::Head), self.zone(BodyZone::Thorax)] {
            if z.max_hp > 0.0 {
                let ratio = (z.hp / z.max_hp).clamp(0.0, 1.0);
                sway += 0.45 * (1.0 - ratio);
            }
        }
        if any_bleeding {
            sway += 0.25;
        }
        if tourniquet_arms {
            sway += 0.15;
        }
        if energy_ratio <= 0.0 {
            sway *= 1.80;
        }
        if adrenaline_active {
            sway = (sway * 0.50).max(1.0);
        }

        let (recoil_mult, ads_speed_mult, reload_speed_mult, med_procedure_speed_mult) =
            match impaired_arms {
                0 => (1.0, 1.0, 1.0, 1.0),
                1 => (1.45, 0.70, 0.72, 0.80),
                _ => (2.10, 0.45, 0.48, 0.62),
            };

        self.movement_speed_mult = speed.clamp(0.15, 1.26);
        self.aim_sway_mult = sway.clamp(1.0, 5.0);
        self.weapon_mods = WeaponHandlingModifiers {
            aim_sway_mult: self.aim_sway_mult,
            recoil_mult,
            ads_speed_mult,
            reload_speed_mult,
            med_procedure_speed_mult,
            left_arm_impaired: left_arm_imp,
            right_arm_impaired: right_arm_imp,
        };
    }

    pub fn recompute_modifiers(&mut self) {
        let pk_str = if self.meta.painkiller_s > 0.0 {
            self.meta.painkiller_strength
        } else {
            0.0
        };
        let adren = self.meta.adrenaline_s > 0.0;
        let comedown = !adren && self.meta.adrenaline_comedown_s > 0.0;
        let energy_ratio = (self.meta.energy / 100.0).clamp(0.0, 1.0);
        self.recompute_modifiers_with_context(pk_str, adren, comedown, energy_ratio);
    }
}

impl Default for PlayerMedicalState {
    fn default() -> Self {
        Self::new()
    }
}
