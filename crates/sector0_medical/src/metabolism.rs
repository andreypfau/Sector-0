use crate::damage::{enter_downed_or_repeat_death, step_medical, vital_zones_depleted};
use crate::zones::{BodyZone, DismembermentKind, LifeState, PlayerMedicalState, WoundKind};

const BASE_ENERGY_DRAIN_PER_S: f32 = 0.028;
const BASE_HYDRATION_DRAIN_PER_S: f32 = 0.042;
const TOXICITY_DECAY_PER_S: f32 = 1.0 / 150.0;
const DEHYDRATION_DPS: f32 = 0.45;
const STARVATION_DPS: f32 = 0.30;
const ACUTE_OVERDOSE_DPS: f32 = 1.20;
const VOMIT_COOLDOWN_MODERATE_S: f32 = 20.0;
const VOMIT_COOLDOWN_ACUTE_S: f32 = 10.0;
const COUGH_INTERVAL_S: f32 = 16.0;

/// Player physical activity level scaling energy & hydration drain rates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ActivityLevel {
    Idle,
    Walk,
    Sprint,
}

/// Tarkov-inspired food & drink provision variants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProvisionKind {
    CanteenWater,
    WaterBottle,
    MreRation,
    TushonkaCan,
    RationBar,
    EnergyDrink,
}

impl ProvisionKind {
    pub fn from_item_id(id: &str) -> Option<Self> {
        match id {
            "canteen_water" => Some(Self::CanteenWater),
            "water_bottle" => Some(Self::WaterBottle),
            "mre_ration" => Some(Self::MreRation),
            "tushonka_can" => Some(Self::TushonkaCan),
            "ration_bar" => Some(Self::RationBar),
            "energy_drink" => Some(Self::EnergyDrink),
            _ => None,
        }
    }
}

/// Blister-pack oral medications.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BlisterDrug {
    Analgin,
    Charcoal,
}

/// Injectable syringe medications with selectable dose (`25 | 50 | 75 | 100` in `0.01 ml`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SyringeDrug {
    Adrenaline,
    Morphine,
}

/// Complete physiological, metabolic, pain, and pharmacology state for a player.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
pub struct MetabolismState {
    pub energy: f32,
    pub hydration: f32,
    pub pain_01: f32,
    pub effective_pain_01: f32,
    pub painkiller_s: f32,
    pub painkiller_strength: f32,
    pub adrenaline_s: f32,
    pub adrenaline_comedown_s: f32,
    pub energy_drink_window_s: f32,
    pub stamina_boost_s: f32,
    pub toxicity_01: f32,
    pub nausea_01: f32,
    pub vomit_cooldown_s: f32,
    pub vomit_event_seq: u16,
    pub cough_cooldown_s: f32,
    pub cough_event_seq: u16,
}

impl MetabolismState {
    pub const fn new() -> Self {
        Self {
            energy: 100.0,
            hydration: 100.0,
            pain_01: 0.0,
            effective_pain_01: 0.0,
            painkiller_s: 0.0,
            painkiller_strength: 0.0,
            adrenaline_s: 0.0,
            adrenaline_comedown_s: 0.0,
            energy_drink_window_s: 0.0,
            stamina_boost_s: 0.0,
            toxicity_01: 0.0,
            nausea_01: 0.0,
            vomit_cooldown_s: 0.0,
            vomit_event_seq: 0,
            cough_cooldown_s: 0.0,
            cough_event_seq: 0,
        }
    }
}

impl Default for MetabolismState {
    fn default() -> Self {
        Self::new()
    }
}

/// Discrete physiological events emitted during a `step_physiology` tick.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MetabolismStepEvents {
    pub vomited: bool,
    pub coughed: bool,
    pub entered_downed: bool,
    pub died: Option<DismembermentKind>,
}

fn distribute_uniform_body_damage(state: &mut PlayerMedicalState, total_damage: f32) {
    if !total_damage.is_finite() || total_damage <= 0.0 {
        return;
    }
    let live_count = state.zones.iter().filter(|z| z.hp > 0.0).count();
    if live_count == 0 {
        return;
    }
    let share = total_damage / (live_count as f32);
    for z in &mut state.zones {
        if z.hp > 0.0 {
            z.hp = (z.hp - share).max(0.0);
        }
    }
}

/// Recomputes `pain_01` and `effective_pain_01` from active wounds, blackouts, and painkillers.
pub fn recompute_pain(state: &mut PlayerMedicalState) {
    let mut light_bleeds = 0usize;
    let mut heavy_bleeds = 0usize;
    let mut fractures = 0usize;
    let mut shrapnel = 0usize;
    let mut burn_sum = 0.0_f32;
    let mut blacked = 0usize;

    for z in &state.zones {
        if z.hp <= 0.0 {
            blacked += 1;
        }
        for w in z.iter_wounds() {
            match w.kind {
                WoundKind::LightBleed => light_bleeds += 1,
                WoundKind::HeavyBleed => heavy_bleeds += 1,
                WoundKind::Fracture => fractures += 1,
                WoundKind::LodgedShrapnel => shrapnel += 1,
                WoundKind::Burn => burn_sum += w.severity_01,
            }
        }
    }

    let raw = (light_bleeds as f32) * 0.24
        + (heavy_bleeds as f32) * 0.45
        + (fractures as f32) * 0.50
        + (shrapnel as f32) * 0.38
        + burn_sum * 0.40
        + (blacked as f32) * 0.34
        + state.pain_shock_01.max(0.0);
    state.meta.pain_01 = raw.clamp(0.0, 1.0);
    let suppression = if state.meta.painkiller_s > 0.0 {
        state.meta.painkiller_strength.clamp(0.0, 0.98)
    } else if state.meta.adrenaline_s > 0.0 {
        0.85
    } else {
        0.0
    };
    state.meta.effective_pain_01 = (state.meta.pain_01 * (1.0 - suppression)).clamp(0.0, 1.0);
}

/// Advances full physiology by `dt` seconds: bleeding, `Downed` real-time bleedout,
/// energy/hydration drain, stomach-blackout coughing, toxicity decay, vomiting, pain, and modifiers.
pub fn step_physiology(
    state: &mut PlayerMedicalState,
    dt: f32,
    activity: ActivityLevel,
) -> MetabolismStepEvents {
    let mut out = MetabolismStepEvents::default();
    if !dt.is_finite() || dt <= 0.0 || state.life_state == LifeState::Dead {
        return out;
    }

    let prev_life = state.life_state;

    // 1. Advance bleeding and real-time Downed bleedout.
    if let Some(dismember) = step_medical(state, dt) {
        out.died = Some(dismember);
        recompute_pain(state);
        return out;
    }

    // 2. Decay hit shock and drug timers.
    state.pain_shock_01 = (state.pain_shock_01 - dt * 0.16).max(0.0);
    if state.meta.painkiller_s > 0.0 {
        state.meta.painkiller_s = (state.meta.painkiller_s - dt).max(0.0);
        if state.meta.painkiller_s <= 0.0 {
            state.meta.painkiller_strength = 0.0;
        }
    }
    if state.meta.adrenaline_s > 0.0 {
        state.meta.adrenaline_s = (state.meta.adrenaline_s - dt).max(0.0);
        if state.meta.adrenaline_s <= 0.0 {
            state.meta.adrenaline_comedown_s = 25.0;
        }
    } else if state.meta.adrenaline_comedown_s > 0.0 {
        state.meta.adrenaline_comedown_s = (state.meta.adrenaline_comedown_s - dt).max(0.0);
    }
    state.meta.energy_drink_window_s = (state.meta.energy_drink_window_s - dt).max(0.0);
    state.meta.stamina_boost_s = (state.meta.stamina_boost_s - dt).max(0.0);

    // 3. Only step full metabolism while Alive.
    if state.life_state == LifeState::Alive {
        let (e_act_mult, h_act_mult) = match activity {
            ActivityLevel::Idle => (1.0_f32, 1.0_f32),
            ActivityLevel::Walk => (1.6, 1.1),
            ActivityLevel::Sprint => (2.4, 1.4),
        };
        let stomach_blacked = state.zone(BodyZone::Stomach).hp <= 0.0;
        let e_stomach_mult = if stomach_blacked { 3.0 } else { 1.0 };
        let h_stomach_mult = if stomach_blacked { 4.5 } else { 1.0 };

        let mut burn_sum = 0.0_f32;
        for z in &state.zones {
            for w in z.iter_wounds() {
                if w.kind == WoundKind::Burn {
                    burn_sum += w.severity_01;
                }
            }
        }

        let mut e_drain = BASE_ENERGY_DRAIN_PER_S * e_act_mult * e_stomach_mult;
        let mut h_drain = BASE_HYDRATION_DRAIN_PER_S * h_act_mult * h_stomach_mult;
        h_drain += 0.06 * burn_sum;
        if state.meta.painkiller_s > 0.0 {
            h_drain += 0.05;
        }
        if state.meta.adrenaline_s > 0.0 {
            h_drain += 0.25;
            e_drain += 0.20;
        } else if state.meta.adrenaline_comedown_s > 0.0 {
            h_drain += 0.15;
        }

        state.meta.energy = (state.meta.energy - e_drain * dt).clamp(0.0, 100.0);
        state.meta.hydration = (state.meta.hydration - h_drain * dt).clamp(0.0, 100.0);

        // Dehydration & starvation HP drain.
        if state.meta.hydration <= 0.0 {
            distribute_uniform_body_damage(state, DEHYDRATION_DPS * dt);
        }
        if state.meta.energy <= 0.0 {
            distribute_uniform_body_damage(state, STARVATION_DPS * dt);
        }

        // Stomach blackout / burns / severe dehydration coughing.
        if stomach_blacked || burn_sum >= 0.4 || state.meta.hydration < 20.0 {
            state.meta.cough_cooldown_s -= dt;
            if state.meta.cough_cooldown_s <= 0.0 {
                state.meta.cough_cooldown_s = COUGH_INTERVAL_S;
                state.meta.cough_event_seq = state.meta.cough_event_seq.wrapping_add(1);
                out.coughed = true;
            }
        } else {
            state.meta.cough_cooldown_s = (state.meta.cough_cooldown_s - dt).max(0.0);
        }

        // Toxicity decay, nausea, and vomiting episodes.
        let hydr_clearance = if state.meta.hydration > 50.0 {
            1.25
        } else {
            1.0
        };
        if state.meta.toxicity_01 > 0.0 {
            state.meta.toxicity_01 = (state.meta.toxicity_01
                - state.meta.toxicity_01 * TOXICITY_DECAY_PER_S * hydr_clearance * dt)
                .clamp(0.0, 1.5);
        }

        if state.meta.toxicity_01 >= 0.75 {
            state.meta.nausea_01 = 1.0;
            state.meta.vomit_cooldown_s -= dt;
            if state.meta.vomit_cooldown_s <= 0.0 {
                let acute = state.meta.toxicity_01 >= 0.92;
                state.meta.vomit_cooldown_s = if acute {
                    VOMIT_COOLDOWN_ACUTE_S
                } else {
                    VOMIT_COOLDOWN_MODERATE_S
                };
                state.meta.vomit_event_seq = state.meta.vomit_event_seq.wrapping_add(1);
                state.meta.hydration = (state.meta.hydration - 18.0).clamp(0.0, 100.0);
                state.meta.energy = (state.meta.energy - 14.0).clamp(0.0, 100.0);
                state.meta.toxicity_01 = (state.meta.toxicity_01 - 0.18).max(0.0);
                out.vomited = true;
            }
            if state.meta.toxicity_01 >= 0.92 {
                let od_dmg = ACUTE_OVERDOSE_DPS * dt;
                state.zone_mut(BodyZone::Head).hp =
                    (state.zone(BodyZone::Head).hp - od_dmg * 0.4).max(0.0);
                state.zone_mut(BodyZone::Thorax).hp =
                    (state.zone(BodyZone::Thorax).hp - od_dmg * 0.6).max(0.0);
            }
        } else if state.meta.toxicity_01 >= 0.50 {
            state.meta.nausea_01 = ((state.meta.toxicity_01 - 0.50) / 0.25).clamp(0.0, 1.0);
            state.meta.vomit_cooldown_s = (state.meta.vomit_cooldown_s - dt).max(0.0);
        } else {
            state.meta.nausea_01 = (state.meta.nausea_01 - dt * 0.25).max(0.0);
            state.meta.vomit_cooldown_s = (state.meta.vomit_cooldown_s - dt).max(0.0);
        }

        if vital_zones_depleted(state) && enter_downed_or_repeat_death(state, None) {
            out.died = Some(DismembermentKind::IntactRagdoll);
        }
    }

    if matches!(prev_life, LifeState::Alive) && matches!(state.life_state, LifeState::Downed { .. })
    {
        out.entered_downed = true;
    }

    recompute_pain(state);
    state.recompute_modifiers();
    out
}

/// Applies one consumed sip/bite/portion of a food or water provision.
pub fn apply_provision_portion(state: &mut PlayerMedicalState, kind: ProvisionKind) {
    if state.life_state != LifeState::Alive {
        return;
    }
    match kind {
        ProvisionKind::CanteenWater => {
            state.meta.hydration = (state.meta.hydration + 26.0).clamp(0.0, 100.0);
        }
        ProvisionKind::WaterBottle => {
            state.meta.hydration = (state.meta.hydration + 24.0).clamp(0.0, 100.0);
        }
        ProvisionKind::MreRation => {
            state.meta.energy = (state.meta.energy + 36.0).clamp(0.0, 100.0);
            state.meta.hydration = (state.meta.hydration - 5.0).clamp(0.0, 100.0);
        }
        ProvisionKind::TushonkaCan => {
            state.meta.energy = (state.meta.energy + 32.0).clamp(0.0, 100.0);
            state.meta.hydration = (state.meta.hydration - 8.0).clamp(0.0, 100.0);
        }
        ProvisionKind::RationBar => {
            state.meta.energy = (state.meta.energy + 18.0).clamp(0.0, 100.0);
            state.meta.hydration = (state.meta.hydration - 7.0).clamp(0.0, 100.0);
        }
        ProvisionKind::EnergyDrink => {
            state.meta.hydration = (state.meta.hydration + 25.0).clamp(0.0, 100.0);
            state.meta.energy = (state.meta.energy + 18.0).clamp(0.0, 100.0);
            state.meta.stamina_boost_s = state.meta.stamina_boost_s.max(90.0);
            state.meta.energy_drink_window_s = 120.0;
            state.meta.toxicity_01 = (state.meta.toxicity_01 + 0.08).clamp(0.0, 1.5);
            if state.meta.adrenaline_s > 0.0 {
                state.meta.toxicity_01 = (state.meta.toxicity_01 + 0.22).clamp(0.0, 1.5);
            }
        }
    }
    state.recompute_modifiers();
}

/// Applies `pill_count` (`1..=3` normal, capped at `6`) oral pills from a blister pack.
pub fn apply_blister_pills(state: &mut PlayerMedicalState, drug: BlisterDrug, pill_count: u8) {
    if state.life_state != LifeState::Alive || pill_count == 0 {
        return;
    }
    let n = pill_count.min(6);
    match drug {
        BlisterDrug::Analgin => {
            let (dur, hydr_pen, tox) = match n {
                1 => (95.0, 6.0, 0.16),
                2 => (185.0, 12.0, 0.34),
                3 => (230.0, 20.0, 0.58),
                extra => (
                    250.0,
                    20.0 + f32::from(extra - 3) * 8.0,
                    0.58 + f32::from(extra - 3) * 0.24,
                ),
            };
            state.meta.painkiller_s = (state.meta.painkiller_s + dur).min(360.0);
            state.meta.painkiller_strength = state.meta.painkiller_strength.max(0.78);
            state.meta.hydration = (state.meta.hydration - hydr_pen).clamp(0.0, 100.0);
            state.meta.toxicity_01 = (state.meta.toxicity_01 + tox).clamp(0.0, 1.5);
        }
        BlisterDrug::Charcoal => {
            let (tox_red, nausea_red) = match n {
                1 => (0.18, 0.30),
                2 => (0.35, 0.60),
                extra => (
                    0.35 + f32::from(extra - 2) * 0.12,
                    (0.60 + f32::from(extra - 2) * 0.20).min(1.0),
                ),
            };
            state.meta.toxicity_01 = (state.meta.toxicity_01 - tox_red).max(0.0);
            state.meta.nausea_01 = (state.meta.nausea_01 - nausea_red).max(0.0);
            state.meta.hydration = (state.meta.hydration - f32::from(n) * 5.0).clamp(0.0, 100.0);
        }
    }
    recompute_pain(state);
    state.recompute_modifiers();
}

/// Applies an injected syringe dose (`dose_ml_q` in `{25, 50, 75, 100}` representing `0.25..1.00 ml`).
/// Works on both `Alive` and `Downed` targets (`Morphine` extends `bleedout_s` by `+15.0 s`).
pub fn apply_syringe_dose(state: &mut PlayerMedicalState, drug: SyringeDrug, dose_ml_q: u8) {
    if state.life_state == LifeState::Dead || dose_ml_q == 0 {
        return;
    }
    let q = dose_ml_q.clamp(25, 100);
    match drug {
        SyringeDrug::Adrenaline => {
            let (dur, tox) = match q {
                0..=25 => (25.0, 0.10),
                26..=50 => (45.0, 0.20),
                51..=75 => (65.0, 0.42),
                _ => (80.0, 0.72),
            };
            state.meta.adrenaline_s = state.meta.adrenaline_s.max(dur);
            state.meta.adrenaline_comedown_s = 0.0;
            state.meta.toxicity_01 = (state.meta.toxicity_01 + tox).clamp(0.0, 1.5);
            if state.meta.energy_drink_window_s > 0.0 {
                state.meta.toxicity_01 = (state.meta.toxicity_01 + 0.22).clamp(0.0, 1.5);
            }
        }
        SyringeDrug::Morphine => {
            let (dur, tox) = match q {
                0..=25 => (120.0, 0.14),
                26..=50 => (220.0, 0.26),
                51..=75 => (265.0, 0.52),
                _ => (300.0, 0.84),
            };
            state.meta.painkiller_s = state.meta.painkiller_s.max(dur);
            state.meta.painkiller_strength = state.meta.painkiller_strength.max(0.95);
            state.meta.toxicity_01 = (state.meta.toxicity_01 + tox).clamp(0.0, 1.5);
            if let LifeState::Downed { bleedout_s } = state.life_state {
                let bonus = if q >= 50 { 15.0 } else { 8.0 };
                state.life_state = LifeState::Downed {
                    bleedout_s: (bleedout_s + bonus).min(120.0),
                };
            }
        }
    }
    recompute_pain(state);
    state.recompute_modifiers();
}

/// Revives a `Downed` player/NPC using `ifak_medkit` on a vital zone once all active bleeds are stopped.
/// Restores any `0 HP` vital zone (`Head`/`Thorax`) to `25% max_hp`.
pub fn revive_downed_with_ifak(state: &mut PlayerMedicalState, vital_zone: BodyZone) -> bool {
    if !vital_zone.is_vital()
        || !matches!(state.life_state, LifeState::Downed { .. })
        || state.any_bleeding()
    {
        return false;
    }
    for vz in [BodyZone::Head, BodyZone::Thorax] {
        if state.zone(vz).hp <= 0.0 {
            state.prior_knockout_zones_mask |= vz.bit();
            let z = state.zone_mut(vz);
            z.hp = (z.max_hp * 0.25).max(1.0);
        }
    }
    state.life_state = LifeState::Alive;
    recompute_pain(state);
    state.recompute_modifiers();
    true
}

/// Emergency adrenaline revival of a `Downed` ally (`dose_ml_q >= 50`).
/// Restores vital `0 HP` zones to `20% max_hp` and grants `40 s` adrenaline without stopping bleeds.
pub fn revive_downed_with_adrenaline(state: &mut PlayerMedicalState, dose_ml_q: u8) -> bool {
    if dose_ml_q < 50 || !matches!(state.life_state, LifeState::Downed { .. }) {
        return false;
    }
    for vz in [BodyZone::Head, BodyZone::Thorax] {
        if state.zone(vz).hp <= 0.0 {
            state.prior_knockout_zones_mask |= vz.bit();
            let z = state.zone_mut(vz);
            z.hp = (z.max_hp * 0.20).max(1.0);
        }
    }
    state.life_state = LifeState::Alive;
    apply_syringe_dose(state, SyringeDrug::Adrenaline, dose_ml_q);
    state.meta.adrenaline_s = state.meta.adrenaline_s.max(40.0);
    true
}
