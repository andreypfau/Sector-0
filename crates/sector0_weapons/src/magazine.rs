use serde::{Deserialize, Serialize};

use crate::spec::{AttachSlotKind, FireMode, TacticalMode, WeaponCatalog, WeaponWearState};

/// Hard maximum round capacity for any magazine (6L31 / SureFire MAG5-60).
pub const MAX_MAG_CAPACITY: usize = 60;

/// Minimum server-enforced interval between single-round mag-pack commits (anti-macro/anti-dupe).
pub const MIN_PACK_STEP_MS: u64 = 320;

/// LIFO cartridge stack stored inside a magazine (`rounds.last()` is the next round fed).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MagazineStack {
    pub mag_id: String,
    pub capacity: u8,
    pub rounds: Vec<u8>,
}

impl MagazineStack {
    pub fn new(mag_id: impl Into<String>, capacity: u8) -> Self {
        Self {
            mag_id: mag_id.into(),
            capacity: capacity.min(MAX_MAG_CAPACITY as u8),
            rounds: Vec::new(),
        }
    }

    pub fn new_filled(mag_id: impl Into<String>, capacity: u8, ammo_id: u8) -> Self {
        let cap = capacity.min(MAX_MAG_CAPACITY as u8);
        let rounds = if ammo_id > 0 {
            vec![ammo_id; usize::from(cap)]
        } else {
            Vec::new()
        };
        Self {
            mag_id: mag_id.into(),
            capacity: cap,
            rounds,
        }
    }

    pub fn effective_capacity(&self) -> usize {
        usize::from(self.capacity).min(MAX_MAG_CAPACITY)
    }

    pub fn len(&self) -> usize {
        self.rounds.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rounds.is_empty()
    }

    pub fn is_full(&self) -> bool {
        self.rounds.len() >= self.effective_capacity()
    }

    pub fn peek_top(&self) -> Option<u8> {
        self.rounds.last().copied()
    }

    /// Pushes one cartridge onto the top of the magazine (LIFO). Returns `false` if full or invalid.
    pub fn push_round(&mut self, ammo_id: u8) -> bool {
        if ammo_id == 0 || self.is_full() {
            return false;
        }
        self.rounds.push(ammo_id);
        true
    }

    /// Pops the top cartridge (last loaded fires first).
    pub fn pop_round(&mut self) -> Option<u8> {
        self.rounds.pop()
    }

    pub fn fill_ratio_01(&self) -> f32 {
        let cap = self.effective_capacity();
        if cap == 0 {
            return 0.0;
        }
        (self.rounds.len() as f32 / cap as f32).clamp(0.0, 1.0)
    }

    /// Diegetic verbal fill estimate for the `J` mag-check action (zero numeric HUD).
    pub fn verbal_estimate_key(&self) -> &'static str {
        let cap = self.effective_capacity();
        if self.rounds.is_empty() || cap == 0 {
            return "empty";
        }
        if self.rounds.len() >= cap {
            return "full";
        }
        let ratio = self.fill_ratio_01();
        if ratio > 0.65 {
            "over_half"
        } else if ratio >= 0.35 {
            "about_half"
        } else if ratio > 0.15 {
            "under_half"
        } else {
            "almost_empty"
        }
    }
}

/// Homogeneous ammo box inventory stack used during magazine packing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AmmoBoxStack {
    pub ammo_id: u8,
    pub count: u8,
    pub capacity: u8,
}

impl AmmoBoxStack {
    pub const fn is_empty(self) -> bool {
        self.count == 0
    }

    pub const fn is_full(self) -> bool {
        self.count >= self.capacity
    }
}

/// Aggregated runtime weapon statistics after applying all equipped modular attachments.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EffectiveWeaponStats {
    pub barrel_len_m: f32,
    pub ergo: f32,
    pub recoil_v_mult: f32,
    pub recoil_h_mult: f32,
    pub vel_mult: f32,
    pub ads_time_mult: f32,
    pub sway_mult: f32,
    pub hipfire_spread_mult: f32,
    pub heat_mult: f32,
    pub reload_time_mult: f32,
    pub flash_mult: f32,
    pub suppressed: bool,
}

/// Outcome returned when `WeaponInstanceState::cycle_fire_shot` successfully fires a chambered round.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FiredRound {
    pub ammo_id: u8,
    pub bolt_locked_open: bool,
    pub heat_01: f32,
    pub shots_fired_total: u32,
}

/// Rejection reasons for firing a weapon instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FireReject {
    UnknownWeapon,
    RateLimited,
    EmptyChamber,
}

/// Rejection reasons for modular attachment swapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwapReject {
    UnknownWeapon,
    UnknownAttachment,
    WrongSlot,
    IncompatibleInterface,
}

/// Mutable runtime state of an individual rifle instance (mirrors server NBT).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WeaponInstanceState {
    pub weapon_id: String,
    pub chamber_ammo: Option<u8>,
    pub mag: Option<MagazineStack>,
    pub attachments: [Option<String>; 5],
    pub fire_mode: FireMode,
    pub tactical_mode: TacticalMode,
    pub bolt_locked_open: bool,
    pub heat_01: f32,
    pub last_shot_ms: u64,
    pub wear: WeaponWearState,
}

impl WeaponInstanceState {
    /// Builds a factory-configured rifle from `catalog`, optionally loaded with `initial_ammo_id`.
    pub fn from_catalog_default(
        catalog: &WeaponCatalog,
        weapon_id: &str,
        initial_ammo_id: Option<u8>,
    ) -> Option<Self> {
        let def = catalog.weapon(weapon_id)?;
        let attachments = def.default_attachments.as_array();
        let mag = def
            .default_attachments
            .mag
            .as_deref()
            .and_then(|id| catalog.attachment(id))
            .map(|att| match initial_ammo_id {
                Some(aid) if aid > 0 => MagazineStack::new_filled(&att.id, att.capacity, aid),
                _ => MagazineStack::new(&att.id, att.capacity),
            });
        let chamber_ammo = initial_ammo_id.filter(|&aid| aid > 0);
        let default_mode = def.fire_modes.first().copied().unwrap_or(FireMode::Semi);

        Some(Self {
            weapon_id: def.id.clone(),
            chamber_ammo,
            mag,
            attachments,
            fire_mode: default_mode,
            tactical_mode: TacticalMode::Off,
            bolt_locked_open: false,
            heat_01: 0.0,
            last_shot_ms: 0,
            wear: def.wear_defaults,
        })
    }

    pub fn attachment_id(&self, slot: AttachSlotKind) -> Option<&str> {
        self.attachments[slot.index()].as_deref()
    }

    /// Dynamic effective shoulder-to-muzzle length (`base_barrel_len_m + muzzle.delta_length_m`).
    pub fn effective_barrel_len_m(&self, catalog: &WeaponCatalog) -> f32 {
        let base = catalog
            .weapon(&self.weapon_id)
            .map(|w| w.base_barrel_len_m)
            .unwrap_or(0.80);
        let muzzle_delta = self
            .attachment_id(AttachSlotKind::Muzzle)
            .and_then(|id| catalog.attachment(id))
            .map(|a| a.delta_length_m)
            .unwrap_or(0.0);
        let total = base + muzzle_delta;
        if total.is_finite() {
            total.max(0.20)
        } else {
            0.80
        }
    }

    pub fn effective_ergo(&self, catalog: &WeaponCatalog) -> f32 {
        self.effective_stats(catalog).ergo
    }

    pub fn effective_recoil_mults(&self, catalog: &WeaponCatalog) -> (f32, f32) {
        let stats = self.effective_stats(catalog);
        (stats.recoil_v_mult, stats.recoil_h_mult)
    }

    /// Computes combined effective weapon stats across the base rifle and all 5 attachment slots.
    pub fn effective_stats(&self, catalog: &WeaponCatalog) -> EffectiveWeaponStats {
        let base_ergo = catalog
            .weapon(&self.weapon_id)
            .map(|w| w.base_ergo)
            .unwrap_or(50.0);
        let barrel_len_m = self.effective_barrel_len_m(catalog);

        let mut ergo = base_ergo;
        let mut recoil_v_mult = 1.0_f32;
        let mut recoil_h_mult = 1.0_f32;
        let mut vel_mult = 1.0_f32;
        let mut ads_time_mult = 1.0_f32;
        let mut sway_mult = 1.0_f32;
        let mut hipfire_spread_mult = 1.0_f32;
        let mut heat_mult = 1.0_f32;
        let mut reload_time_mult = 1.0_f32;
        let mut flash_mult = 1.0_f32;

        for slot in AttachSlotKind::ALL {
            if let Some(att) = self
                .attachment_id(slot)
                .and_then(|id| catalog.attachment(id))
            {
                ergo += att.ergo_delta;
                recoil_v_mult *= att.recoil_v_mult;
                recoil_h_mult *= att.recoil_h_mult;
                vel_mult *= att.vel_mult;
                ads_time_mult *= att.ads_time_mult;
                sway_mult *= att.sway_mult;
                // Tactical laser hipfire tighten only applies while the laser emitter is actually active.
                if slot != AttachSlotKind::TacticalSide || self.tactical_mode.has_laser() {
                    hipfire_spread_mult *= att.hipfire_spread_mult;
                }
                heat_mult *= att.heat_mult;
                reload_time_mult *= att.reload_time_mult;
                if slot == AttachSlotKind::Muzzle {
                    flash_mult = att.flash_mult;
                }
            }
        }

        EffectiveWeaponStats {
            barrel_len_m,
            ergo: if ergo.is_finite() {
                ergo.clamp(0.0, 100.0)
            } else {
                50.0
            },
            recoil_v_mult: sanitize_mult(recoil_v_mult, 0.25, 2.5),
            recoil_h_mult: sanitize_mult(recoil_h_mult, 0.25, 2.5),
            vel_mult: sanitize_mult(vel_mult, 0.5, 1.5),
            ads_time_mult: sanitize_mult(ads_time_mult, 0.4, 2.5),
            sway_mult: sanitize_mult(sway_mult, 0.3, 2.5),
            hipfire_spread_mult: sanitize_mult(hipfire_spread_mult, 0.3, 2.5),
            heat_mult: sanitize_mult(heat_mult, 0.5, 3.0),
            reload_time_mult: sanitize_mult(reload_time_mult, 0.5, 2.5),
            flash_mult: sanitize_mult(flash_mult, 0.0, 2.0),
            suppressed: flash_mult < 0.30,
        }
    }

    /// Fires the chambered round, feeds the next LIFO round from the magazine, updates bolt-lock,
    /// heat, and lifetime shot counter.
    pub fn cycle_fire_shot(
        &mut self,
        catalog: &WeaponCatalog,
        now_ms: u64,
    ) -> Result<FiredRound, FireReject> {
        let weapon = catalog
            .weapon(&self.weapon_id)
            .ok_or(FireReject::UnknownWeapon)?;
        let min_interval_ms = weapon.shot_interval_ms();
        // Server FixedUpdate advances `now_ms` in discrete 50 ms ticks, whereas rifle intervals
        // (e.g. 75 ms M4A1, 92 ms AK-12) are not multiples of 50 ms. Allow half a tick of arrival
        // quantization while advancing `last_shot_ms` by `min_interval_ms` so sustained RPM stays
        // exact without dropping every second shot on tick boundaries.
        const TICK_QUANT_ALLOWANCE_MS: u64 = 26;
        let due_ms = self.last_shot_ms.saturating_add(min_interval_ms);
        if self.wear.shots_fired_total > 0
            && (now_ms.saturating_add(TICK_QUANT_ALLOWANCE_MS) < due_ms)
        {
            return Err(FireReject::RateLimited);
        }

        let fired_ammo = self.chamber_ammo.take().ok_or(FireReject::EmptyChamber)?;

        if let Some(next_round) = self.mag.as_mut().and_then(MagazineStack::pop_round) {
            self.chamber_ammo = Some(next_round);
            self.bolt_locked_open = false;
        } else {
            self.chamber_ammo = None;
            self.bolt_locked_open = weapon.has_bolt_hold_open;
        }

        let heat_mult = self.effective_stats(catalog).heat_mult;
        let prev_heat = if self.heat_01.is_finite() {
            self.heat_01.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.heat_01 = (prev_heat + weapon.heat_per_shot * heat_mult).clamp(0.0, 1.0);
        self.last_shot_ms = if self.wear.shots_fired_total == 0 {
            now_ms
        } else {
            due_ms.max(now_ms.saturating_sub(TICK_QUANT_ALLOWANCE_MS))
        };
        self.wear.shots_fired_total = self.wear.shots_fired_total.saturating_add(1);

        Ok(FiredRound {
            ammo_id: fired_ammo,
            bolt_locked_open: self.bolt_locked_open,
            heat_01: self.heat_01,
            shots_fired_total: self.wear.shots_fired_total,
        })
    }

    /// Inserts `new_mag` and returns the previously inserted magazine (if any).
    ///
    /// Tactical reload (`dry == false` with a round chambered) preserves the `+1` chambered round;
    /// dry reload (`dry == true` or empty chamber) chambers the top LIFO round and closes the bolt.
    pub fn apply_reload(
        &mut self,
        mut new_mag: MagazineStack,
        dry: bool,
        has_bho: bool,
    ) -> Option<MagazineStack> {
        let old_mag = self.mag.take();
        if dry || self.chamber_ammo.is_none() {
            self.chamber_ammo = new_mag.pop_round();
            self.bolt_locked_open = if self.chamber_ammo.is_some() {
                false
            } else {
                has_bho && self.bolt_locked_open
            };
        } else {
            self.bolt_locked_open = false;
        }

        self.attachments[AttachSlotKind::Mag.index()] = Some(new_mag.mag_id.clone());
        self.mag = Some(new_mag);
        old_mag
    }

    /// Validates whether `new_att_id` (or `None` to detach) is compatible with `slot` on this rifle.
    pub fn validate_attach_swap(
        &self,
        catalog: &WeaponCatalog,
        slot: AttachSlotKind,
        new_att_id: Option<&str>,
    ) -> Result<(), SwapReject> {
        let weapon = catalog
            .weapon(&self.weapon_id)
            .ok_or(SwapReject::UnknownWeapon)?;
        if let Some(att_id) = new_att_id {
            let att = catalog
                .attachment(att_id)
                .ok_or(SwapReject::UnknownAttachment)?;
            if att.slot != slot {
                return Err(SwapReject::WrongSlot);
            }
            if att.mount_interface != weapon.slot_interfaces.for_slot(slot) {
                return Err(SwapReject::IncompatibleInterface);
            }
        }
        Ok(())
    }

    /// Validates and applies a slot swap, returning the previously equipped attachment ID.
    pub fn apply_attach_swap(
        &mut self,
        catalog: &WeaponCatalog,
        slot: AttachSlotKind,
        new_att_id: Option<String>,
    ) -> Result<Option<String>, SwapReject> {
        self.validate_attach_swap(catalog, slot, new_att_id.as_deref())?;
        let old = std::mem::replace(&mut self.attachments[slot.index()], new_att_id);
        if slot == AttachSlotKind::TacticalSide {
            self.tactical_mode = TacticalMode::Off;
        }
        Ok(old)
    }
}

/// Rejection reasons for server-authoritative magazine packing/unpacking steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackReject {
    SessionClosed,
    TooFast,
    SlotTampered,
    IncompatibleCaliber,
    MagFull,
    BoxEmpty,
    MagEmpty,
    BoxFull,
    AmmoMismatch,
    InvalidAmmo,
}

/// Server-authoritative slot-locked session ensuring zero cartridge duplication during packing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActiveMagPackSession {
    pub mag_slot: u8,
    pub box_slot: u8,
    pub mag_nonce: u64,
    pub box_nonce: u64,
    pub last_commit_ms: u64,
}

impl ActiveMagPackSession {
    pub const fn open(
        mag_slot: u8,
        box_slot: u8,
        mag_nonce: u64,
        box_nonce: u64,
        now_ms: u64,
    ) -> Self {
        Self {
            mag_slot,
            box_slot,
            mag_nonce,
            box_nonce,
            last_commit_ms: now_ms,
        }
    }

    pub const fn is_active(&self) -> bool {
        self.mag_nonce != 0 && self.box_nonce != 0
    }

    pub fn close(&mut self) {
        self.mag_nonce = 0;
        self.box_nonce = 0;
    }

    /// Atomically moves 1 round from `box_stack` into `mag` if timing, nonces, caliber, and bounds pass.
    ///
    /// Invariant: `usize::from(box_stack.count) + mag.rounds.len()` is preserved on every path.
    pub fn try_load_one(
        &mut self,
        catalog: &WeaponCatalog,
        now_ms: u64,
        cur_mag_nonce: u64,
        cur_box_nonce: u64,
        mag: &mut MagazineStack,
        box_stack: &mut AmmoBoxStack,
    ) -> Result<u8, PackReject> {
        self.check_session_and_rate(now_ms, cur_mag_nonce, cur_box_nonce)?;

        if box_stack.ammo_id == 0 || catalog.ammo(box_stack.ammo_id).is_none() {
            return Err(PackReject::InvalidAmmo);
        }
        if !catalog.mag_accepts_ammo(&mag.mag_id, box_stack.ammo_id) {
            return Err(PackReject::IncompatibleCaliber);
        }
        if box_stack.count == 0 {
            return Err(PackReject::BoxEmpty);
        }
        if mag.is_full() {
            return Err(PackReject::MagFull);
        }

        let ammo_id = box_stack.ammo_id;
        box_stack.count -= 1;
        mag.rounds.push(ammo_id);
        self.last_commit_ms = now_ms;
        Ok(ammo_id)
    }

    /// Atomically moves 1 round from the top of `mag` back into `box_stack`.
    ///
    /// Invariant: `usize::from(box_stack.count) + mag.rounds.len()` is preserved on every path.
    pub fn try_unload_one(
        &mut self,
        catalog: &WeaponCatalog,
        now_ms: u64,
        cur_mag_nonce: u64,
        cur_box_nonce: u64,
        mag: &mut MagazineStack,
        box_stack: &mut AmmoBoxStack,
    ) -> Result<u8, PackReject> {
        self.check_session_and_rate(now_ms, cur_mag_nonce, cur_box_nonce)?;

        let top_ammo = mag.peek_top().ok_or(PackReject::MagEmpty)?;
        if top_ammo == 0 || catalog.ammo(top_ammo).is_none() {
            return Err(PackReject::InvalidAmmo);
        }
        if !catalog.mag_accepts_ammo(&mag.mag_id, top_ammo) {
            return Err(PackReject::IncompatibleCaliber);
        }
        if box_stack.is_full() {
            return Err(PackReject::BoxFull);
        }
        if box_stack.ammo_id != 0 && box_stack.ammo_id != top_ammo {
            return Err(PackReject::AmmoMismatch);
        }

        let popped = mag.pop_round().ok_or(PackReject::MagEmpty)?;
        if box_stack.ammo_id == 0 {
            box_stack.ammo_id = popped;
        }
        box_stack.count += 1;
        self.last_commit_ms = now_ms;
        Ok(popped)
    }

    fn check_session_and_rate(
        &mut self,
        now_ms: u64,
        cur_mag_nonce: u64,
        cur_box_nonce: u64,
    ) -> Result<(), PackReject> {
        if !self.is_active() {
            return Err(PackReject::SessionClosed);
        }
        if cur_mag_nonce != self.mag_nonce || cur_box_nonce != self.box_nonce {
            self.close();
            return Err(PackReject::SlotTampered);
        }
        if now_ms < self.last_commit_ms || now_ms - self.last_commit_ms < MIN_PACK_STEP_MS {
            return Err(PackReject::TooFast);
        }
        Ok(())
    }
}

fn sanitize_mult(v: f32, min: f32, max: f32) -> f32 {
    if v.is_finite() {
        v.clamp(min, max)
    } else {
        1.0
    }
}

#[cfg(test)]
mod cadence_tests {
    use super::*;

    #[test]
    fn full_auto_cadence_survives_50ms_tick_quantization_without_bypassing_rpm() {
        let json = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../assets/weapons/weapons_catalog.json"),
        )
        .expect("weapons catalog");
        let cat = WeaponCatalog::load_from_json(&json).expect("parse catalog");
        for (weapon_id, rpm) in [("m4a1_block2", 800.0_f64), ("ak12_2023", 650.0_f64)] {
            let cal = &cat.weapon(weapon_id).expect("def").caliber;
            let ammo = cat.ammo.iter().find(|a| &a.caliber == cal).expect("ammo").ammo_id;
            let mut w = WeaponInstanceState::from_catalog_default(&cat, weapon_id, Some(ammo))
                .expect("weapon");
            let interval_ms = 60_000.0 / rpm;
            // Simulate 15 shots fired on exact client RPM cadence, quantized to 50 ms server ticks.
            let mut accepted = 0;
            for shot in 0..15u64 {
                let client_ms = (shot as f64 * interval_ms).round() as u64;
                let server_tick_ms = ((client_ms + 25) / 50) * 50;
                if w.cycle_fire_shot(&cat, server_tick_ms).is_ok() {
                    accepted += 1;
                }
            }
            assert_eq!(accepted, 15, "{weapon_id} dropped shots on 50 ms server ticks");

            // Same-tick burst spam must still be rejected.
            let mut cheat = WeaponInstanceState::from_catalog_default(&cat, weapon_id, Some(ammo))
                .expect("weapon");
            assert!(cheat.cycle_fire_shot(&cat, 1000).is_ok());
            assert_eq!(cheat.cycle_fire_shot(&cat, 1000), Err(FireReject::RateLimited));
        }
    }

    #[test]
    fn tactical_hipfire_tighten_requires_active_laser_not_flashlight_only() {
        let json = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../assets/weapons/weapons_catalog.json"),
        )
        .expect("weapons catalog");
        let cat = WeaponCatalog::load_from_json(&json).expect("parse catalog");
        let mut rifle =
            WeaponInstanceState::from_catalog_default(&cat, "ak12_2023", None).expect("ak12");
        rifle
            .apply_attach_swap(
                &cat,
                AttachSlotKind::TacticalSide,
                Some("tac_klesh2ps".to_owned()),
            )
            .expect("attach klesh2ps");

        rifle.tactical_mode = TacticalMode::Off;
        assert!((rifle.effective_stats(&cat).hipfire_spread_mult - 1.0).abs() < 1e-6);

        rifle.tactical_mode = TacticalMode::Flashlight;
        assert!(
            (rifle.effective_stats(&cat).hipfire_spread_mult - 1.0).abs() < 1e-6,
            "flashlight-only mode must not tighten hipfire spread"
        );

        rifle.tactical_mode = TacticalMode::IrFlood;
        assert!(
            (rifle.effective_stats(&cat).hipfire_spread_mult - 1.0).abs() < 1e-6,
            "IR flood without laser must not tighten hipfire spread"
        );

        rifle.tactical_mode = TacticalMode::FlashlightLaser;
        assert!(
            (rifle.effective_stats(&cat).hipfire_spread_mult - 0.72).abs() < 1e-5,
            "flashlight+laser must apply 0.72x hipfire tighten"
        );

        rifle.tactical_mode = TacticalMode::LaserVis;
        assert!((rifle.effective_stats(&cat).hipfire_spread_mult - 0.72).abs() < 1e-5);
    }
}
