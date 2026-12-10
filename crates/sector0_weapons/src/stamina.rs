use crate::stance::PlayerStance;

pub const STAMINA_MAX: f32 = 100.0;
pub const LEG_EXHAUST_ENTER: f32 = 12.0;
pub const LEG_EXHAUST_CLEAR: f32 = 28.0;
pub const ARM_EXHAUST_ENTER: f32 = 10.0;
pub const ARM_EXHAUST_CLEAR: f32 = 26.0;

pub const JUMP_BASE_LEG_COST: f32 = 12.0;
pub const JUMP_MIN_LEG_STAMINA: f32 = 12.0;
pub const JUMP_FATIGUE_MAX: f32 = 3.0;
pub const JUMP_FATIGUE_DECAY_PER_S: f32 = 0.42;

pub const ROLL_LEG_COST: f32 = 13.0;
pub const ROLL_COOLDOWN_S: f32 = 1.15;

pub const SPRINT_LEG_DRAIN_PER_S: f32 = 3.75;
pub const TAC_SPRINT_LEG_DRAIN_PER_S: f32 = 8.0;
pub const TAC_SPRINT_MIN_LEG_START: f32 = 55.0;
pub const TAC_SPRINT_MIN_LEG_KEEP: f32 = 30.0;

pub const ADS_ARM_DRAIN_MIN_PER_S: f32 = 2.75;
pub const ADS_ARM_DRAIN_MAX_PER_S: f32 = 4.75;
pub const HOLD_BREATH_ARM_DRAIN_PER_S: f32 = 8.0;
pub const HOLD_BREATH_MIN_ARM_STAMINA: f32 = 12.0;
pub const MELEE_BASH_ARM_COST: f32 = 8.0;

pub const LEG_REGEN_IDLE_PER_S: f32 = 16.0;
pub const LEG_REGEN_CROUCH_PRONE_PER_S: f32 = 21.0;
pub const LEG_REGEN_WALK_PER_S: f32 = 8.0;
pub const ARM_REGEN_PER_S: f32 = 22.0;

pub const ENCUMBRANCE_LIGHT_KG: f32 = 12.0;
pub const ENCUMBRANCE_COMBAT_KG: f32 = 26.0;
pub const ENCUMBRANCE_HEAVY_KG: f32 = 42.0;

/// Encumbrance scaling derived from `total_gear_kg` (Spec §7.3; hooked into Block 3 stamina & Block 5 gear).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EncumbranceProfile {
    pub stamina_drain_mult: f32,
    pub jump_height_mult: f32,
    pub move_speed_mult: f32,
    pub tac_sprint_allowed: bool,
}

impl Default for EncumbranceProfile {
    fn default() -> Self {
        Self {
            stamina_drain_mult: 1.0,
            jump_height_mult: 1.0,
            move_speed_mult: 1.0,
            tac_sprint_allowed: true,
        }
    }
}

/// Evaluates the 4-band Tarkov-style encumbrance curve for `total_gear_kg` (Spec §7.3).
pub fn compute_encumbrance_profile(total_gear_kg: f32) -> EncumbranceProfile {
    let kg = sanitize_non_neg(total_gear_kg);
    if kg <= ENCUMBRANCE_LIGHT_KG {
        EncumbranceProfile::default()
    } else if kg <= ENCUMBRANCE_COMBAT_KG {
        let t = (kg - ENCUMBRANCE_LIGHT_KG) / (ENCUMBRANCE_COMBAT_KG - ENCUMBRANCE_LIGHT_KG);
        EncumbranceProfile {
            stamina_drain_mult: lerp(1.00, 1.24, t),
            jump_height_mult: lerp(1.00, 0.92, t),
            move_speed_mult: lerp(1.00, 0.94, t),
            tac_sprint_allowed: true,
        }
    } else if kg <= ENCUMBRANCE_HEAVY_KG {
        let t = (kg - ENCUMBRANCE_COMBAT_KG) / (ENCUMBRANCE_HEAVY_KG - ENCUMBRANCE_COMBAT_KG);
        EncumbranceProfile {
            stamina_drain_mult: lerp(1.24, 1.58, t),
            jump_height_mult: lerp(0.92, 0.80, t),
            move_speed_mult: lerp(0.94, 0.84, t),
            tac_sprint_allowed: true,
        }
    } else {
        EncumbranceProfile {
            stamina_drain_mult: 1.85,
            jump_height_mult: 0.70,
            move_speed_mult: 0.76,
            tac_sprint_allowed: false,
        }
    }
}

/// Jump execution profile returned when checking or consuming a Tarkov-style fatigued jump (Spec §5.3).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JumpProfile {
    pub allowed: bool,
    pub height_mult: f32,
    pub horiz_mult: f32,
    pub landing_slow_s: f32,
    pub landing_slow_mult: f32,
    pub cooldown_s: f32,
    /// `0` = fresh, `1` = 2nd jump effort, `2` = 3rd+ heavy jump.
    pub effort_tier: u8,
}

impl JumpProfile {
    pub const BLOCKED: Self = Self {
        allowed: false,
        height_mult: 0.0,
        horiz_mult: 0.0,
        landing_slow_s: 0.0,
        landing_slow_mult: 1.0,
        cooldown_s: 0.0,
        effort_tier: 3,
    };
}

/// Per-tick physical context passed into `PlayerStaminaState::step`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StaminaStepInput {
    pub dt_s: f32,
    pub stance: PlayerStance,
    pub on_ground: bool,
    pub moving: bool,
    pub sprinting: bool,
    pub tac_sprinting: bool,
    pub ads_held: bool,
    pub hold_breath: bool,
    pub mounted: bool,
    /// Effective weapon ergonomics `0..100` (lower ergo / heavier rig drains `arm_stamina` faster).
    pub weapon_ergo: f32,
    /// Arm injury multiplier (`1.0` healthy, `1.6` one arm impaired/fractured, `2.2` both/blacked).
    pub arm_injury_drain_mult: f32,
    /// Hydration ratio `0..1` (low hydration slows regen).
    pub hydration_01: f32,
    /// Energy ratio `0..1` (low energy slows regen).
    pub energy_01: f32,
    /// True when any light/heavy bleed is active.
    pub bleeding: bool,
    /// True when adrenaline or energy drink buff is active (`+55%` regen).
    pub adrenaline_boost: bool,
    /// Total carried equipment mass (`kg`).
    pub total_gear_kg: f32,
    /// True in `GameMode::Creative` or `GameMode::Spectator` (bypasses all stamina drain & gating).
    pub creative_exempt: bool,
}

impl Default for StaminaStepInput {
    fn default() -> Self {
        Self {
            dt_s: 0.05,
            stance: PlayerStance::Standing,
            on_ground: true,
            moving: false,
            sprinting: false,
            tac_sprinting: false,
            ads_held: false,
            hold_breath: false,
            mounted: false,
            weapon_ergo: 60.0,
            arm_injury_drain_mult: 1.0,
            hydration_01: 1.0,
            energy_01: 1.0,
            bleeding: false,
            adrenaline_boost: false,
            total_gear_kg: 0.0,
            creative_exempt: false,
        }
    }
}

/// Server-authoritative (and client-predicted) strictly diegetic dual stamina state (Spec §5.3).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerStaminaState {
    pub leg_stamina: f32,
    pub arm_stamina: f32,
    pub jump_fatigue_stack: f32,
    pub jump_cooldown_s: f32,
    pub roll_cooldown_s: f32,
    pub landing_slow_remaining_s: f32,
    pub landing_slow_mult: f32,
    pub leg_exhausted: bool,
    pub arm_exhausted: bool,
    pub total_gear_kg: f32,
    pub creative_exempt: bool,
}

impl Default for PlayerStaminaState {
    fn default() -> Self {
        Self::new()
    }
}

impl PlayerStaminaState {
    pub const fn new() -> Self {
        Self {
            leg_stamina: STAMINA_MAX,
            arm_stamina: STAMINA_MAX,
            jump_fatigue_stack: 0.0,
            jump_cooldown_s: 0.0,
            roll_cooldown_s: 0.0,
            landing_slow_remaining_s: 0.0,
            landing_slow_mult: 1.0,
            leg_exhausted: false,
            arm_exhausted: false,
            total_gear_kg: 0.0,
            creative_exempt: false,
        }
    }

    pub fn encumbrance(&self) -> EncumbranceProfile {
        if self.creative_exempt {
            EncumbranceProfile::default()
        } else {
            compute_encumbrance_profile(self.total_gear_kg)
        }
    }

    pub fn can_sprint(&self) -> bool {
        self.creative_exempt || !self.leg_exhausted
    }

    pub fn can_tac_sprint(&self, already_tac_sprinting: bool) -> bool {
        if self.creative_exempt {
            return true;
        }
        if self.leg_exhausted || !self.encumbrance().tac_sprint_allowed {
            return false;
        }
        let threshold = if already_tac_sprinting {
            TAC_SPRINT_MIN_LEG_KEEP
        } else {
            TAC_SPRINT_MIN_LEG_START
        };
        self.leg_stamina >= threshold
    }

    pub fn can_hold_breath(&self) -> bool {
        self.creative_exempt
            || (!self.arm_exhausted && self.arm_stamina >= HOLD_BREATH_MIN_ARM_STAMINA)
    }

    pub fn can_ads(&self) -> bool {
        self.creative_exempt || !self.arm_exhausted
    }

    pub fn can_roll(&self) -> bool {
        self.creative_exempt
            || (!self.leg_exhausted
                && self.roll_cooldown_s <= 0.0
                && self.leg_stamina >= ROLL_LEG_COST)
    }

    pub fn can_melee_bash(&self) -> bool {
        self.creative_exempt || (!self.arm_exhausted && self.arm_stamina >= MELEE_BASH_ARM_COST)
    }

    pub fn is_heavy_exertion(&self) -> bool {
        !self.creative_exempt && (self.leg_exhausted || self.leg_stamina < 40.0)
    }

    /// Computes the jump height/speed/landing-slow tier for a jump initiated right now.
    pub fn peek_jump_profile(&self) -> JumpProfile {
        if self.creative_exempt {
            return JumpProfile {
                allowed: true,
                height_mult: 1.0,
                horiz_mult: 1.0,
                landing_slow_s: 0.0,
                landing_slow_mult: 1.0,
                cooldown_s: 0.0,
                effort_tier: 0,
            };
        }
        if self.leg_exhausted
            || self.leg_stamina < JUMP_MIN_LEG_STAMINA
            || self.jump_cooldown_s > 0.0
        {
            return JumpProfile::BLOCKED;
        }
        let enc = self.encumbrance();
        if self.jump_fatigue_stack < 0.6 && self.leg_stamina >= 45.0 {
            JumpProfile {
                allowed: true,
                height_mult: 1.00 * enc.jump_height_mult,
                horiz_mult: 1.00,
                landing_slow_s: 0.12,
                landing_slow_mult: 0.88,
                cooldown_s: 0.20,
                effort_tier: 0,
            }
        } else if self.jump_fatigue_stack < 1.5 && self.leg_stamina >= 35.0 {
            JumpProfile {
                allowed: true,
                height_mult: 0.86 * enc.jump_height_mult,
                horiz_mult: 0.82,
                landing_slow_s: 0.24,
                landing_slow_mult: 0.72,
                cooldown_s: 0.38,
                effort_tier: 1,
            }
        } else {
            JumpProfile {
                allowed: true,
                height_mult: 0.72 * enc.jump_height_mult,
                horiz_mult: 0.65,
                landing_slow_s: 0.42,
                landing_slow_mult: 0.55,
                cooldown_s: 0.65,
                effort_tier: 2,
            }
        }
    }

    /// Consumes a jump if permitted, updating `leg_stamina`, `jump_fatigue_stack`, `jump_cooldown_s`,
    /// and arming the post-landing slowdown window.
    pub fn try_consume_jump(&mut self) -> JumpProfile {
        let profile = self.peek_jump_profile();
        if !profile.allowed || self.creative_exempt {
            return profile;
        }
        let enc = self.encumbrance();
        let cost =
            JUMP_BASE_LEG_COST * (1.0 + 0.25 * self.jump_fatigue_stack) * enc.stamina_drain_mult;
        self.leg_stamina = (self.leg_stamina - cost).clamp(0.0, STAMINA_MAX);
        self.jump_fatigue_stack = (self.jump_fatigue_stack + 1.0).min(JUMP_FATIGUE_MAX);
        self.jump_cooldown_s = profile.cooldown_s;
        self.landing_slow_remaining_s = profile.landing_slow_s;
        self.landing_slow_mult = profile.landing_slow_mult;
        self.update_exhaustion_flags();
        profile
    }

    /// Consumes stamina for a tactical combat roll (`-26.0 × encumbrance`).
    pub fn try_consume_roll(&mut self) -> bool {
        if self.creative_exempt {
            return true;
        }
        if !self.can_roll() {
            return false;
        }
        let cost = ROLL_LEG_COST * self.encumbrance().stamina_drain_mult;
        self.leg_stamina = (self.leg_stamina - cost).clamp(0.0, STAMINA_MAX);
        self.roll_cooldown_s = ROLL_COOLDOWN_S;
        self.update_exhaustion_flags();
        true
    }

    /// Consumes `arm_stamina` for a rifle melee bash (`-16.0`).
    pub fn try_consume_melee_bash(&mut self) -> bool {
        if self.creative_exempt {
            return true;
        }
        if !self.can_melee_bash() {
            return false;
        }
        self.arm_stamina = (self.arm_stamina - MELEE_BASH_ARM_COST).clamp(0.0, STAMINA_MAX);
        self.update_exhaustion_flags();
        true
    }

    /// Consumes leg and arm stamina for a validated parkour move (Creative/Spectator exempt).
    pub fn try_consume_parkour(&mut self, leg_cost: f32, arm_cost: f32) -> bool {
        if self.creative_exempt {
            return true;
        }
        let enc = self.encumbrance().stamina_drain_mult;
        let need_leg = (leg_cost.max(0.0) * 0.5 * enc).min(STAMINA_MAX);
        let need_arm = (arm_cost.max(0.0) * 0.5 * enc).min(STAMINA_MAX);
        if self.leg_exhausted || self.leg_stamina < need_leg * 0.5 || self.arm_stamina < need_arm * 0.5 {
            return false;
        }
        self.leg_stamina = (self.leg_stamina - need_leg).clamp(0.0, STAMINA_MAX);
        self.arm_stamina = (self.arm_stamina - need_arm).clamp(0.0, STAMINA_MAX);
        self.update_exhaustion_flags();
        true
    }

    /// Active horizontal movement speed multiplier combining encumbrance + ground-only post-jump landing slow.
    pub fn effective_move_speed_mult(&self) -> f32 {
        self.effective_move_speed_mult_for(true)
    }

    /// Active horizontal movement speed multiplier for the given ground state.
    /// Landing slow applies strictly on ground touchdown so mid-air arcs are never damped.
    pub fn effective_move_speed_mult_for(&self, on_ground: bool) -> f32 {
        if self.creative_exempt {
            return 1.0;
        }
        let enc_mult = self.encumbrance().move_speed_mult;
        let land_mult = if on_ground && self.landing_slow_remaining_s > 0.0 {
            self.landing_slow_mult.clamp(0.45, 1.0)
        } else {
            1.0
        };
        (enc_mult * land_mult).clamp(0.42, 1.0)
    }

    /// Advances timers, drain, recovery, and hysteresis over `input.dt_s`.
    pub fn step(&mut self, input: StaminaStepInput) {
        self.total_gear_kg = sanitize_non_neg(input.total_gear_kg);
        self.creative_exempt = input.creative_exempt;
        if input.creative_exempt {
            self.leg_stamina = STAMINA_MAX;
            self.arm_stamina = STAMINA_MAX;
            self.jump_fatigue_stack = 0.0;
            self.jump_cooldown_s = 0.0;
            self.roll_cooldown_s = 0.0;
            self.landing_slow_remaining_s = 0.0;
            self.landing_slow_mult = 1.0;
            self.leg_exhausted = false;
            self.arm_exhausted = false;
            return;
        }

        let dt = sanitize_clamped(input.dt_s, 0.0, 0.25, 0.0);
        if dt <= 0.0 {
            return;
        }

        self.jump_cooldown_s = (self.jump_cooldown_s - dt).max(0.0);
        self.roll_cooldown_s = (self.roll_cooldown_s - dt).max(0.0);
        if input.on_ground {
            self.jump_fatigue_stack =
                (self.jump_fatigue_stack - JUMP_FATIGUE_DECAY_PER_S * dt).max(0.0);
            if self.landing_slow_remaining_s > 0.0 {
                self.landing_slow_remaining_s = (self.landing_slow_remaining_s - dt).max(0.0);
                if self.landing_slow_remaining_s <= 0.0 {
                    self.landing_slow_mult = 1.0;
                }
            }
        }

        let enc = self.encumbrance();
        let energy_01 = sanitize_clamped(input.energy_01, 0.0, 1.0, 1.0);
        let hydration_01 = sanitize_clamped(input.hydration_01, 0.0, 1.0, 1.0);
        let metab_min = energy_01.min(hydration_01);
        let metab_regen = if metab_min < 0.35 {
            lerp(0.55, 1.0, metab_min / 0.35)
        } else {
            1.0
        };
        let bleed_regen = if input.bleeding { 0.72 } else { 1.0 };
        let drug_regen = if input.adrenaline_boost { 1.55 } else { 1.0 };
        let regen_mult = metab_regen * bleed_regen * drug_regen;

        // 1) Leg stamina drain / recovery
        let effective_tac = input.tac_sprinting && self.can_tac_sprint(true);
        let effective_sprint = (input.sprinting || effective_tac) && self.can_sprint();
        if effective_tac {
            self.leg_stamina -= TAC_SPRINT_LEG_DRAIN_PER_S * enc.stamina_drain_mult * dt;
        } else if effective_sprint {
            self.leg_stamina -= SPRINT_LEG_DRAIN_PER_S * enc.stamina_drain_mult * dt;
        } else if input.on_ground {
            let base_regen = if input.moving {
                LEG_REGEN_WALK_PER_S
            } else {
                match input.stance {
                    PlayerStance::Standing => LEG_REGEN_IDLE_PER_S,
                    PlayerStance::Crouching | PlayerStance::Prone => LEG_REGEN_CROUCH_PRONE_PER_S,
                }
            };
            self.leg_stamina += base_regen * regen_mult * dt;
        }
        self.leg_stamina = self.leg_stamina.clamp(0.0, STAMINA_MAX);

        // 2) Arm & breath stamina drain / recovery
        let ergo_01 = sanitize_clamped(input.weapon_ergo, 0.0, 100.0, 60.0) / 100.0;
        let arm_injury_mult = sanitize_clamped(input.arm_injury_drain_mult, 1.0, 2.5, 1.0);
        let holding_ads = input.ads_held && !self.arm_exhausted;
        if holding_ads && !input.mounted {
            let posture_mult = match input.stance {
                PlayerStance::Standing => 1.0,
                PlayerStance::Crouching => 0.65,
                PlayerStance::Prone => 0.20,
            };
            let base_ads_drain = ADS_ARM_DRAIN_MAX_PER_S
                - (ADS_ARM_DRAIN_MAX_PER_S - ADS_ARM_DRAIN_MIN_PER_S) * ergo_01;
            let mut total_arm_drain = base_ads_drain * posture_mult * arm_injury_mult;
            if input.hold_breath && self.can_hold_breath() {
                total_arm_drain += HOLD_BREATH_ARM_DRAIN_PER_S;
            }
            self.arm_stamina -= total_arm_drain * dt;
        } else if holding_ads && input.mounted && input.hold_breath && self.can_hold_breath() {
            // Mounted rests arm weight (0 ADS drain), only breath-hold costs breath stamina
            self.arm_stamina -= (HOLD_BREATH_ARM_DRAIN_PER_S * 0.65) * dt;
        } else {
            self.arm_stamina += ARM_REGEN_PER_S * regen_mult * dt;
        }
        self.arm_stamina = self.arm_stamina.clamp(0.0, STAMINA_MAX);

        self.update_exhaustion_flags();
    }

    fn update_exhaustion_flags(&mut self) {
        if self.leg_stamina < LEG_EXHAUST_ENTER {
            self.leg_exhausted = true;
        } else if self.leg_stamina >= LEG_EXHAUST_CLEAR {
            self.leg_exhausted = false;
        }
        if self.arm_stamina < ARM_EXHAUST_ENTER {
            self.arm_exhausted = true;
        } else if self.arm_stamina >= ARM_EXHAUST_CLEAR {
            self.arm_exhausted = false;
        }
    }

    pub fn leg_stamina_q(&self) -> u8 {
        ((self.leg_stamina / STAMINA_MAX).clamp(0.0, 1.0) * 255.0).round() as u8
    }

    pub fn arm_stamina_q(&self) -> u8 {
        ((self.arm_stamina / STAMINA_MAX).clamp(0.0, 1.0) * 255.0).round() as u8
    }

    pub fn jump_fatigue_q(&self) -> u8 {
        ((self.jump_fatigue_stack / JUMP_FATIGUE_MAX).clamp(0.0, 1.0) * 255.0).round() as u8
    }

    pub fn landing_slow_mult_q(&self) -> u8 {
        (self.landing_slow_mult.clamp(0.0, 1.0) * 255.0).round() as u8
    }

    pub fn total_weight_kg_q(&self) -> u16 {
        (sanitize_non_neg(self.total_gear_kg) * 100.0)
            .round()
            .clamp(0.0, f32::from(u16::MAX)) as u16
    }
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

#[inline]
fn sanitize_non_neg(v: f32) -> f32 {
    if v.is_finite() { v.max(0.0) } else { 0.0 }
}

#[inline]
fn sanitize_clamped(v: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(min, max)
    } else {
        fallback
    }
}
