# Immersive Medical, Metabolism, 3D Minigames & Unified PBD Ragdoll Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build `Sector-0`'s Tarkov-inspired 7-zone physiology, energy/hydration metabolism, tactile 3D PiP treatment minigames (for self, allies, and test NPCs), unified player+NPC 7-node PBD ragdoll, redesigned HUD, standalone physiological post-shader, and Russian audio feedback.

**Architecture:** Extend pure simulation crate `crates/sector0_medical` with wound instances, anatomical hit routing, metabolism/pharmacology/toxicity, future armor/weapon contracts, and server-authoritative treatment sessions; synchronize over `sector0:v1` (`0x28..0x2C`) with zero collision against `feat/uav-ecosystem`. On the Fabric client, build a RenderPearl 3D PiP character/limb renderer (`MedicalInspectionPipRenderer`), reusable 3-tab `DragDropTrayWidget`, MLRS-style `MedicalCalloutRenderer`, unified `HumanoidRagdollSolver` (replacing `CorpseRagdollPool`), and standalone `MedicalFxData` UBO (`32` bytes) for `s0_medical_fx.fsh`.

**Tech Stack:** Rust (`edition = 2024`, `nightly-2026-09-02`, Bevy ECS `0.20.1`, `mcrs` rev `0a84dab7ddbb3b2763d9673f8f84b671002da808`), Java 25 / Fabric Loom (`MC 26.4-snapshot-7`, RenderPearl PiP, GLSL 330 `std140`), Bedrock `geckolib_model` (`1.12.0`) via Blockbench MCP, JUnit 5, `sector0-qa` MCP.

**Spec:** [docs/superpowers/specs/2026-12-08-immersive-medical-metabolism-ragdoll-design.md](../specs/2026-12-08-immersive-medical-metabolism-ragdoll-design.md)

## Global Constraints

- `crates/sector0_medical` and `crates/sector0_protocol` MUST NOT depend on `bevy`, `tokio`, or `mcrs_minecraft_server` (`AGENTS.md`).
- Zero `unwrap()`, `expect()`, `panic!()`, or unchecked indexing outside `#[cfg(test)]`; validate every `f32`/`f64` for finiteness.
- Protocol channel `sector0:v1`: strict Rust ↔ Java big-endian lockstep; reserve `0x01..0x27` untouched for `main` + `feat/uav-ecosystem`, use `0x28..0x2C` exclusively; keep `0x0A MedicalState` backwards compatible.
- `s0_medical_fx.fsh` uses standalone `MedicalFxData` UBO (`2 vec4 = 32` bytes), leaving `Sector0ShaderData` (`57 vec4`) and `cinema_{low,medium,high}.json` untouched; yield cleanly to `FLIR`/`NVG` (`0.25×` tint) and work when cinema shaders are `OFF`.
- All 3D models follow Bedrock `geckolib_model` (`1.12.0`), `16 u = 1 m`, nose `-Z`, right `+X`, up `+Y`, bottom `y = 0`, pixel-art `1 px/u` voxel geometry, zero Z-fighting.
- All voice audio (`med.*`) uses Russian vocalizations (`44100 Hz` mono Vorbis `.ogg`, `-16 LUFS`).
- All medical `Screen`s set `isPauseScreen() == false`; no magical pause of `Downed` `bleedout_s` from opening a menu; `key.sector0.medical_inspect` defaults to `KEY_GRAVE` (`~`/`Ё`), never conflicting with `KEY_H` (ESS).
- Git safety: work on a dedicated feature branch/worktree (`feat/immersive-medical`), never run blind `git add -A` while parallel WIP assets exist in the root checkout.

## Review Focus

1. **Concurrent ally treatment & lock release on disconnect/out-of-range:** Two medics trying to treat the same target's zone simultaneously must reject the second with `RejectedBusy`, and moving `> 2.5 m` away or disconnecting must immediately release the lock (pinned in Task 3 & Task 6).
2. **Real-time `Downed` bleedout race without menu pause:** Opening `[F]` inspection on a `Downed` target with `HeavyBleed` and `bleedout_s = 2.0 s` must keep ticking at `2.0×`, drop to `0.35×` only after active bleeds are physically stopped, and transition cleanly to `Dead` + cancel active session if timer expires mid-minigame (pinned in Task 2 & Task 3).
3. **Forged / illegal wire actions (`0x28..0x2C`):** Spoofed fast-forward commits (`< 0.35 s/step`), `param_u8 = 0`/`255`, `tourniquet_cat` on `Head`, `cms_kit` inside enclosed armor cab, or non-finite floats must be rejected cleanly with `ProtocolError` or typed `MedicalSessionAck` without healing or consuming items (pinned in Task 3 & Task 4).
4. **Survival-mode NBT charge mutation & final charge consumption:** Consuming the last pill in `analgin_blister`, last `0.25 ml` in `adrenaline_syringe`, or last `15 HP` in `ifak_medkit` in Survival mode must atomically replace or clear the slot with zero duplication or `0`-charge zombie stacks (pinned in Task 5).
5. **Post-mortem corpse & respawn isolation:** A tank track crushing a player's `Dead` corpse after that player already respawned (via `0x2C`) must update only the corpse (`CorpsePostMortemUpdate 0x2C`) without hurting/teleporting the live respawned player or crashing on expired corpse IDs (pinned in Task 6 & Task 9).

---

## File Structure Overview

- **Pure Rust Simulation (`crates/sector0_medical/src/`):** `zones.rs`, `damage.rs`, `metabolism.rs` (new), `treatment.rs` (new), `armor_hook.rs` (new), `lib.rs`.
- **Lockstep Wire Protocol:** `crates/sector0_protocol/src/{limits,messages,codec}.rs` ↔ `client/.../protocol/{Sector0Limits,Sector0Messages,Sector0Codec}.java`.
- **Rust Server (`crates/sector0_server/src/`):** `medical_items.rs` (new), `equipment_items.rs`, `medical_plugin.rs`, `npc_plugin.rs`, `ballistics_plugin.rs`, `destruct_plugin.rs`, `vehicle_plugin.rs`, `commands.rs`, `lib.rs`.
- **3D Assets & Textures:** `assets/medical/<10 ids>/`, `assets/medical/_overlays/<6 ids>/`, `assets/provisions/<6 ids>/`, `client/src/main/resources/assets/sector0/{items,models/item,textures/item,textures/vfx/capillaries_mask.png,textures/hud/med_icons.png,shaders/post/s0_medical_fx.fsh,post_effect/medical_fx.json,sounds/med/*,sounds.json,lang/*}`.
- **Java Client (`client/src/main/java/com/sector0/client/`):**
  - `medical/`: `MedicalAssetRegistry.java`, `MedicalClientState.java`, `MedicalHintProfile.java`, `MedicalPoseAnimator.java`.
  - `medical/ui/`: `MedicalInspectionPipRenderer.java`, `DragDropTrayWidget.java`, `MedicalCalloutRenderer.java`, `MedicalInspectionScreen.java`, `LimbMinigameController.java`, `BlisterPackScreen.java`, `SyringeDoseScreen.java`, `MedicalDeathOverlay.java`.
  - `vfx/`: `HumanoidRagdollSolver.java` (new), `RagdollNpcManager.java`, `Sector0VfxRenderer.java`, `Sector0ParticleEmitter.java` (delete `CorpseRagdollPool.java`).
  - `render/` & `audio/`: `MedicalShaderBridge.java` (new), `MedicalAudioController.java` (new), `Sector0AudioEngine.java`.
  - `hud/`, `input/`, `mixin/`, `state/`: `Sector0HudRenderer.java`, `Sector0Keybinds.java`, `HudMixin.java`, `CameraMixin.java`, `KeyboardInputMixin.java`, `AvatarRendererMixin.java`, `GameRendererMixin.java`, `PostPassMixin.java`, `ClientWorldState.java`, `Sector0ClientMod.java`.

---

## Phase 1: Pure Rust Medical Core & Lockstep Wire Protocol

### Task 1: 7-Zone Wounds, Anatomical Routing, Limp/Hand Modifiers & Future Armor Hook

**Files:**
- Create: `crates/sector0_medical/src/armor_hook.rs`
- Modify: `crates/sector0_medical/src/zones.rs`
- Modify: `crates/sector0_medical/src/damage.rs`
- Modify: `crates/sector0_medical/src/lib.rs`
- Test: `crates/sector0_medical/tests/tarkov_medical.rs`

**Interfaces:**
- Consumes: existing `BodyZone`, `LifeState`, `DismembermentKind` in `crates/sector0_medical`.
- Produces:
  - `WoundKind { LightBleed, HeavyBleed, Fracture, LodgedShrapnel, Burn }`, `WoundInstance { wound_id: u8, kind: WoundKind, severity_01: f32, surface_side: u8, surface_u: f32, surface_v: f32 }` (cap `MAX_WOUNDS_PER_ZONE = 4`).
  - `DRESS_PLASTER`, `DRESS_BANDAGE`, `DRESS_TOURNIQUET`, `DRESS_SPLINT`, `DRESS_STAPLES`, `DRESS_TAMPONADE: u8`.
  - `LimpMode { None, SingleLeg { left_injured: bool }, BothLegs }`, `WeaponHandlingModifiers { aim_sway_mult, recoil_mult, ads_speed_mult, reload_speed_mult, med_procedure_speed_mult, left_arm_impaired, right_arm_impaired }`.
  - `DamageCause { Shrapnel, Ballistic, Blast, Backblast, Fire, BluntImpact, TrackCrush, VehicleInterior, Fall }`, `AnatomicalHit { zone, surface_side, surface_u, surface_v }`.
  - `resolve_anatomical_hit(foot_pos: [f64; 3], yaw_rad: f32, hit_pos: [f64; 3], incoming_dir: [f32; 3]) -> AnatomicalHit`.
  - `ArmorZonePlate`, `ArmorLoadout`, `BallisticHitInput`, `ArmoredHitResolution`, `resolve_armored_hit(state: &mut PlayerMedicalState, armor: &mut ArmorLoadout, hit: BallisticHitInput, rng_unit: f32) -> MedicalDamageOutcome`.
  - `apply_anatomical_damage(state: &mut PlayerMedicalState, hit: AnatomicalHit, damage: f32, cause: DamageCause, caliber_mm: f32, overpressure_kpa: f32, blast_dist_m: f32, rng_unit: f32) -> MedicalDamageOutcome`.
  - `classify_unified_dismemberment(zone: BodyZone, overkill_ratio: f32, cause: DamageCause, caliber_mm: f32, overpressure_kpa: f32, blast_dist_m: f32) -> DismembermentKind` (also callable post-mortem on `Dead` / `Downed` / `KnockedDown`).
  - `apply_blacked_leg_sprint_tick(state: &mut PlayerMedicalState, dt: f32)` (deals `2.5 HP / 0.75 s` for 1 leg, `4.5 HP / 0.75 s` for 2 legs with `0.70×` overflow).

- [ ] **Step 1: Write failing tests in `crates/sector0_medical/tests/tarkov_medical.rs`**

Add tests pinning exact spec values (and update legacy thresholds `DEFAULT_BLEEDOUT_S = 30.0`, `SingleLeg = 0.55`, `OVERKILL_ZONE_DESTROYED = 5.0`):
- `anatomical_hit_splits_left_right_arms_and_legs_by_local_x`: verify `local_x = -0.30, local_y = 1.15` → `LeftArm`, `local_x = +0.30, local_y = 0.40` → `RightLeg`, `surface_side/u/v` within `[0.15, 0.85]`.
- `single_vs_double_leg_fracture_limp_modes_and_sprint_tick`: 1 broken leg → `LimpMode::SingleLeg` & `movement_speed_mult == 0.55`; 2 broken legs → `LimpMode::BothLegs` & `movement_speed_mult == 0.32`; sprinting on `0 HP` leg applies `2.5 HP` (`0.70×` overflow) and raises pain.
- `stomach_zero_hp_overflow_is_1_5x_and_limb_is_0_7x`: verify overflow multipliers (`Stomach × 1.50`, `LeftArm × 0.70`).
- `strict_dismemberment_threshold_for_living_downed_and_postmortem`: `12.7 mm` kill → `IntactRagdoll`; `30 mm` or `overkill >= 5.0` → `ZoneDestroyed`; `TrackCrush` → `Crushed`; `overpressure >= 600 kPa && dist <= 3.5 m` → `FullBlastScatter`; verify post-mortem call on `Dead` state also returns `Crushed` / `ZoneDestroyed`.
- `armor_hook_stops_sub_pen_round_and_applies_blunt_without_bleed`: `ArmorZonePlate { zone_mask: THORAX, armor_class: 4, durability: 50.0, blunt_throughput: 0.15 }` stops `pen_power = 28.0` round, reduces plate durability, deals `flesh_damage * 0.15`, adds zero bleeding wounds.

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p sector0_medical`
Expected: FAIL with missing types/functions (`WoundKind`, `resolve_anatomical_hit`, `armor_hook`, etc.).

- [ ] **Step 3: Implement `zones.rs`, `damage.rs`, `armor_hook.rs`, and re-exports in `lib.rs`**

Implement the structs and functions listed in **Interfaces** using pure `f32`/`f64` math with `.is_finite()` guards; preserve legacy `apply_zone_damage` as a thin compatibility delegate to `apply_anatomical_damage` so callers compile cleanly during migration. Add `DismembermentKind::Crushed` alongside existing variants and `ZoneHealth::base_max_hp`, `max_hp_cap`, `dressings_mask`, `wounds` (fixed/bounded up to `4`, merging `Burn` severity or replacing lowest-severity duplicate when full).

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test -p sector0_medical; cargo clippy -p sector0_medical --all-targets -- -D warnings`
Expected: PASS, 0 warnings.

- [ ] **Step 5: Commit**

```powershell
git add crates/sector0_medical
git commit -m "feat(medical): add 7-zone wounds, anatomical routing, limp modifiers, and armor hook"
```

---

### Task 2: Metabolism, Pain, Pharmacology, Toxicity/Vomit & Real-Time `Downed` Revival

**Files:**
- Create: `crates/sector0_medical/src/metabolism.rs`
- Modify: `crates/sector0_medical/src/zones.rs`
- Modify: `crates/sector0_medical/src/damage.rs`
- Modify: `crates/sector0_medical/src/lib.rs`
- Test: `crates/sector0_medical/tests/metabolism_and_pharma.rs`

**Interfaces:**
- Consumes: `PlayerMedicalState`, `BodyZone`, `WoundKind`, `LifeState` from Task 1.
- Produces:
  - `MetabolismState { energy: f32, hydration: f32, pain_01: f32, effective_pain_01: f32, recent_hit_shock: f32, painkiller_s: f32, painkiller_strength: f32, adrenaline_s: f32, adrenaline_comedown_s: f32, energy_drink_window_s: f32, toxicity_01: f32, nausea_01: f32, vomit_cooldown_s: f32, vomit_event_seq: u16, cough_cooldown_s: f32, cough_event_seq: u16 }`.
  - `ActivityLevel { Idle, Walk, Sprint }`.
  - `ProvisionKind { CanteenWater, WaterBottle, MreRation, TushonkaCan, RationBar, EnergyDrink }`.
  - `BlisterDrug { Analgin, Charcoal }`, `SyringeDrug { Adrenaline, Morphine }`.
  - `MetabolismStepEvents { vomited: bool, coughed: bool, entered_downed: bool, died: Option<DismembermentKind> }`.
  - `step_physiology(state: &mut PlayerMedicalState, dt: f32, activity: ActivityLevel) -> MetabolismStepEvents`.
  - `apply_provision_portion(state: &mut PlayerMedicalState, kind: ProvisionKind)`.
  - `apply_blister_pills(state: &mut PlayerMedicalState, drug: BlisterDrug, pill_count: u8)`.
  - `apply_syringe_dose(state: &mut PlayerMedicalState, drug: SyringeDrug, dose_ml_q: u8)` (`25 | 50 | 75 | 100` representing `0.25..1.00 ml`).
  - `revive_downed_with_ifak(state: &mut PlayerMedicalState, vital_zone: BodyZone) -> bool`.
  - `revive_downed_with_adrenaline(state: &mut PlayerMedicalState, dose_ml_q: u8) -> bool`.

- [ ] **Step 1: Write failing tests in `crates/sector0_medical/tests/metabolism_and_pharma.rs`**

Pin all spec values and **Review Focus #2**:
- `stomach_zero_hp_accelerates_drain_and_triggers_cough`: `Stomach == 0 HP` drains `hydration` at `0.042 * 4.5 / s` and `energy` at `0.028 * 3.0 / s` and increments `cough_event_seq`.
- `dehydration_and_starvation_damage_and_penalties`: `hydration == 0` deals `0.45 HP/s`; `energy == 0` caps speed `×0.72`, raises sway `×1.8`, deals `0.30 HP/s`.
- `overdose_from_pills_and_adrenaline_triggers_vomit_and_charcoal_clears_it`: `3` analgin pills (`+0.58`) + `0.50 ml` adrenaline (`+0.20`) pushes `toxicity_01 >= 0.75` → `vomited == true`, `hydration -= 18`, `energy -= 14`, `toxicity_01 -= 0.18`; `2` charcoal pills drop `toxicity_01` by `0.35` and `nausea_01` by `0.60`.
- `energy_drink_plus_adrenaline_synergy_adds_0_22_toxicity`: verify `+0.22` cardiac synergy within `120 s` window.
- `downed_bleedout_ticks_realtime_doubles_on_heavy_bleed_slows_when_stopped_and_revives`: *(Review Focus #2)* `Downed { bleedout_s: 30.0 }` with `HeavyBleed` ticks down `2.0×` (`-4.0 s` over `2.0 s`), never pauses on inspection; once bleeds removed, ticks at `0.35×`; `morphine_syringe (50)` adds `+15.0 s`; `revive_downed_with_ifak` requires zero active bleeds and restores vital zone to `25% max_hp_cap`; `revive_downed_with_adrenaline (50)` revives immediately to `20% max_hp_cap` even while bleeding.

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p sector0_medical --test metabolism_and_pharma`
Expected: FAIL with missing `metabolism` module.

- [ ] **Step 3: Implement `crates/sector0_medical/src/metabolism.rs` and wire into `PlayerMedicalState`**

Embed `pub meta: MetabolismState` on `PlayerMedicalState` (default `energy = 100.0`, `hydration = 100.0`). Implement `step_physiology` combining wound bleeding, `Downed` bleedout multipliers (`2.0×` if any `HeavyBleed`, `1.0×` if `LightBleed`, `0.35×` if all bleeds stopped), metabolism drain, toxicity decay ($\tau = 150\text{ s}$, `1.25×` faster when `hydration > 50`), vomit loop (`18–25 s` at `0.75..0.92`, `10 s` + `1.2 HP/s` Head/Thorax at `>= 0.92`), pain calculation & painkiller suppression, and `recompute_modifiers()`.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test -p sector0_medical; cargo clippy -p sector0_medical --all-targets -- -D warnings`
Expected: PASS, 0 warnings.

- [ ] **Step 5: Commit**

```powershell
git add crates/sector0_medical
git commit -m "feat(medical): add Tarkov metabolism, pharmacology, overdose vomiting, and downed revival"
```

---

### Task 3: Server-Authoritative Treatment State Machine (`treatment.rs`)

**Files:**
- Create: `crates/sector0_medical/src/treatment.rs`
- Modify: `crates/sector0_medical/src/lib.rs`
- Test: `crates/sector0_medical/tests/treatment_sessions.rs`

**Interfaces:**
- Consumes: `PlayerMedicalState`, `BodyZone`, `WoundKind`, `DRESS_*`, `apply_blister_pills`, `apply_syringe_dose`, `revive_downed_*` from Tasks 1–2.
- Produces:
  - `MedItemKind { FieldPlaster, AsepticBandage, TourniquetCat, AluSplint, IfakMedkit, CmsKit, AnalginBlister, CharcoalBlister, AdrenalineSyringe, MorphineSyringe }`.
  - `TargetRef { SelfPlayer(u32), AllyPlayer(u32), RagdollNpc(u32) }`.
  - `CabContext { OnFoot, OpenVehicle { speed_mps: f32 }, EnclosedVehicle { speed_mps: f32 } }`.
  - `StepCommitKind { Plaster, BandageWrapStep, TourniquetTurn, TourniquetLock, SplintStrap, IfakTick, CmsExtract, CmsStaple, BlisterTake, SyringeInject, IfakReviveTick, TamponadeStep }`.
  - `SessionRejectReason { CabCramped, TargetBusy, OutOfRange, InvalidItemOrTarget, StepTooFast, TargetDead }`.
  - `ActiveSession { session_id: u32, medic_id: u32, target: TargetRef, zone: BodyZone, wound_id: u8, item: MedItemKind, item_slot: u8, required_steps: u8, completed_steps: u8, last_step_time_s: f32, started_at_s: f32 }`.
  - `TreatmentLedger` with `start_session(...)`, `commit_step(...)`, `cancel_session(...)`, `release_medic(...)`, `cancel_sessions_for_target(...)`, `can_treat_target(medic_team: Option<u8>, target_team: Option<u8>) -> bool` (v1 returns `true`).

- [ ] **Step 1: Write failing tests in `crates/sector0_medical/tests/treatment_sessions.rs`**

Pin all legality rules and **Review Focus #1, #2, #3**:
- `heavy_bleed_limb_requires_tourniquet_while_head_torso_uses_tamponade`: `TourniquetCat` on `Head`/`Thorax`/`Stomach` returns `Err(InvalidItemOrTarget)`; `AsepticBandage` (`6..8` tamponade steps) or `IfakMedkit` stops `HeavyBleed` on `Thorax` and sets `DRESS_TAMPONADE`.
- `enclosed_cab_allows_upper_body_and_quick_meds_blocks_leg_splint_and_cms`: inside `EnclosedVehicle`, `AluSplint` on `LeftLeg` and `CmsKit` return `Err(CabCramped)`; `AsepticBandage` on `RightArm`/`Thorax`, `AnalginBlister`, and `AdrenalineSyringe` succeed.
- `cms_extracts_shrapnel_then_staples_and_reduces_max_hp_cap`: 2-stage CMS on `0 HP` arm with `LodgedShrapnel` requires `CmsExtract` before `CmsStaple`, restores `hp = 1.0`, `max_hp_cap = 39.0` (`65%` of `60.0`), second CMS drops cap to `31.2` (`80%` of `39.0`).
- `concurrent_medic_lock_rejects_second_and_releases_on_disconnect`: *(Review Focus #1)* medic A locks `AllyPlayer(2)` `Thorax`; medic B gets `Err(TargetBusy)`; `release_medic(medic_a)` lets medic B immediately acquire lock.
- `anti_speedhack_and_forged_params_rejected`: *(Review Focus #3)* committing `BandageWrapStep` after `0.05 s` (`< 0.35 s`) returns `Err(StepTooFast)`; `BlisterTake` with `param_u8 = 0` or `7` and `SyringeInject` with `param_u8 = 33` return `Err(InvalidItemOrTarget)`.
- `target_dying_mid_session_cancels_active_session`: *(Review Focus #2)* `cancel_sessions_for_target` cleans up lock and returns cancelled session IDs so server emits `MedicalSessionAck::Cancelled`.

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p sector0_medical --test treatment_sessions`
Expected: FAIL with missing `treatment` module.

- [ ] **Step 3: Implement `crates/sector0_medical/src/treatment.rs` and export in `lib.rs`**

Implement `required_steps_for_wound` scaling from `severity_01` and `med_procedure_speed_mult` (exact step counts/durations from spec §4.3), `TreatmentLedger` with per-`(TargetRef, BodyZone)` lock table, minimum inter-step dwell checks (`0.35 s` wrap/tamponade/ratchet/staple, `1.1 s` plaster, `0.4 s` IFAK tick), and `can_treat_target` hook.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test -p sector0_medical; cargo clippy -p sector0_medical --all-targets -- -D warnings`
Expected: PASS, 0 warnings.

- [ ] **Step 5: Commit**

```powershell
git add crates/sector0_medical
git commit -m "feat(medical): add server-authoritative treatment session state machine"
```

---

### Task 4: Lockstep Wire Protocol `0x28..0x2C` (Rust ↔ Java)

**Files:**
- Modify: `crates/sector0_protocol/src/limits.rs`
- Modify: `crates/sector0_protocol/src/messages.rs`
- Modify: `crates/sector0_protocol/src/codec.rs`
- Modify: `client/src/main/java/com/sector0/client/protocol/Sector0Limits.java`
- Modify: `client/src/main/java/com/sector0/client/protocol/Sector0Messages.java`
- Modify: `client/src/main/java/com/sector0/client/protocol/Sector0Codec.java`
- Test: `crates/sector0_protocol/tests/wire_roundtrip.rs`
- Test: `client/src/test/java/com/sector0/client/protocol/MedicalProtocolRoundtripTest.java`

**Interfaces:**
- Consumes: wire enums `BodyZone`, `LifeStateKind`, `NpcPosture`, `DismembermentKind` (`+ Crushed = 3`).
- Produces:
  - Client discriminants `0x28..0x2C`: `MedicalSessionRequestMsg`, `MedicalActionCommitMsg`, `ProvisionConsumeActionMsg`, `MedicalInspectQueryMsg`, `MedicalRespawnRequestMsg`.
  - Server discriminants `0x28..0x2C`: `MedicalDetailedStateMsg`, `MedicalInspectSnapshotMsg`, `MedicalSessionAckMsg`, `PeerMedicalVisualSyncMsg`, `CorpsePostMortemUpdateMsg`.
  - Shared wire DTOs: `WoundWireEntry`, `DetailedZoneEntry`, `WeaponModsWire`.
  - Limits: `MAX_WOUNDS_PER_ZONE = 4`, `MAX_MED_ITEM_ID_LEN = 32`.

- [ ] **Step 1: Write failing Rust & Java wire roundtrip + fuzz/guard tests**

In `crates/sector0_protocol/tests/wire_roundtrip.rs` and `MedicalProtocolRoundtripTest.java`:
- Roundtrip every new Client (`0x28..0x2C`) and Server (`0x28..0x2C`) message with exact field equality.
- Cross-language hex golden vector check: assert Rust-encoded bytes for `MedicalDetailedStateMsg` and `MedicalActionCommitMsg` decode identically in Java `Sector0Codec.decodeServer` / `encodeClient`.
- Reject invalid tags, `wounds.len() > 4`, `item_id.len() > 32`, and `NaN`/`Infinity` floats *(Review Focus #3)* with `ProtocolError` / `Sector0ProtocolException`.
- Confirm legacy `0x0A MedicalState` still roundtrips identically.

- [ ] **Step 2: Run Rust & Java protocol tests to verify failure**

Run: `cargo test -p sector0_protocol; cd client; .\gradlew.bat test --tests com.sector0.client.protocol.MedicalProtocolRoundtripTest --no-daemon`
Expected: FAIL with missing message types/discriminants.

- [ ] **Step 3: Implement Rust & Java `0x28..0x2C` messages, limits, and codecs in lockstep**

Add exact big-endian encode/decode arms matching spec §8.1–8.2; add `DismembermentKind::Crushed = 3` on both sides; keep `0x01..0x27` untouched.

- [ ] **Step 4: Run Rust & Java protocol tests to verify pass**

Run: `cargo test -p sector0_protocol; cargo clippy -p sector0_protocol --all-targets -- -D warnings; cd client; .\gradlew.bat test --tests "com.sector0.client.protocol.*" --no-daemon`
Expected: PASS, 0 warnings.

- [ ] **Step 5: Commit**

```powershell
git add crates/sector0_protocol client/src/main/java/com/sector0/client/protocol client/src/test/java/com/sector0/client/protocol
git commit -m "feat(protocol): add lockstep medical, metabolism, and corpse wire packets 0x28..0x2C"
```

---

## Phase 2: Server Integration, Unified NPCs, Post-Mortem Corpses & 16 Custom Items

### Task 5: 16 Medical & Provision Custom Items with Survival-Safe NBT Charge Mutation

**Files:**
- Create: `crates/sector0_server/src/medical_items.rs`
- Modify: `crates/sector0_server/src/equipment_items.rs`
- Modify: `crates/sector0_server/src/commands.rs`
- Modify: `crates/sector0_server/src/lib.rs`
- Test: `crates/sector0_server/tests/medical_items_nbt.rs`

**Interfaces:**
- Consumes: `equipment_items::{SECTOR0_ITEM_TAG_KEY, place_equipment_in_slot, EquipmentRequestSource}`, `MedItemKind`, `ProvisionKind`.
- Produces:
  - Constants for all 16 IDs (`field_plaster`, `aseptic_bandage`, `tourniquet_cat`, `alu_splint`, `ifak_medkit`, `cms_kit`, `analgin_blister`, `charcoal_blister`, `adrenaline_syringe`, `morphine_syringe`, `canteen_water`, `water_bottle`, `mre_ration`, `tushonka_can`, `ration_bar`, `energy_drink`).
  - NBT keys: `SECTOR0_MED_CHARGES_KEY = "sector0_med_charges"`, `SECTOR0_MED_MAX_CHARGES_KEY = "sector0_med_max_charges"`, `SECTOR0_BLISTER_MASK_KEY = "sector0_blister_mask"`.
  - `build_medical_or_provision_stack(item_id: &str, charges: u16, table: &ItemTable) -> Option<ItemStack>`.
  - `read_slot_medical_item(slots: &Slots, slot: u16, custom_data: &Query<&CustomData>) -> Option<(String, u16, u16)>`.
  - `consume_slot_charges(world_or_cmds, player: Entity, slot: u16, amount: u16, ...) -> bool` (atomically replaces slot with decremented `ItemStack` or clears to `None` when `charges == 0`, except `canteen_water` which stays at `0` refillable!).
  - `/s0 give_medkit` OP command granting all 16 items cleanly into available slots.

- [ ] **Step 1: Write failing tests in `crates/sector0_server/tests/medical_items_nbt.rs`**

Pin **Review Focus #4**:
- `all_16_items_have_canonical_ids_proxy_kinds_and_initial_charges`: verify every ID from spec §5.2–5.3 builds with exact `MaxStackSize`, `ItemModel`, `ItemName`, and initial charge (`ifak = 300`, `cms = 5`, `analgin = 6`, `syringes = 100` representing `1.00 ml`, `canteen = 4`, etc.).
- `survival_charge_decrement_replaces_stack_and_clears_on_zero`: consuming `2` pills from `6` leaves `4` in `CustomData`; consuming the final `25` (`0.25 ml`) from `adrenaline_syringe` removes the stack (`None`) in Survival mode via `EquipmentRequestSource`; consuming the final sip of `canteen_water` leaves `0` charges without destroying the canteen.
- `over_consumption_rejected_without_mutation`: requesting `3` pills when only `2` remain returns `false` and leaves `2` untouched.

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p sector0_server --test medical_items_nbt`
Expected: FAIL with missing `medical_items`.

- [ ] **Step 3: Implement `medical_items.rs`, extend `equipment_items.rs` stack replacement, and wire `/s0 give_medkit` in `commands.rs`**

Expose a generalized `replace_slot_stack(...)` helper in `equipment_items.rs` that handles both Creative (`creative_set`) and Survival (`EquipmentRequestSource` slot replacement/clear), reusing `despawn_if_rejected` so rejected stacks never leak.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test -p sector0_server --test medical_items_nbt; cargo clippy -p sector0_server --all-targets -- -D warnings`
Expected: PASS, 0 warnings.

- [ ] **Step 5: Commit**

```powershell
git add crates/sector0_server/src/medical_items.rs crates/sector0_server/src/equipment_items.rs crates/sector0_server/src/commands.rs crates/sector0_server/src/lib.rs crates/sector0_server/tests/medical_items_nbt.rs
git commit -m "feat(server): add 16 medical/provision items with Survival-safe NBT charge mutation"
```

---

### Task 6: Server Medical Plugin, Anatomical Damage Routing, Fall Damage, Knockdown, Respawn & `PlayerCorpseEntity`

**Files:**
- Modify: `crates/sector0_server/src/medical_plugin.rs`
- Modify: `crates/sector0_server/src/ballistics_plugin.rs`
- Modify: `crates/sector0_server/src/destruct_plugin.rs`
- Modify: `crates/sector0_server/src/vehicle_plugin.rs`
- Modify: `crates/sector0_server/src/commands.rs`
- Test: `crates/sector0_server/tests/medical_server_e2e.rs`

**Interfaces:**
- Consumes: `sector0_medical::{apply_anatomical_damage, step_physiology, TreatmentLedger, ...}`, `medical_items`, wire `0x28..0x2C`, `Sector0ClientPacket`.
- Produces:
  - Extended `PlayerMedicalDamageEvent { player, hit: AnatomicalHit, damage, cause: DamageCause, caliber_mm, overpressure_kpa, blast_dist_m, impulse }`.
  - `PlayerPostureState { Normal, KnockedDown { remaining_s, impulse }, GettingUp { remaining_s } }` component on `Player`.
  - `PlayerCorpseEntity { corpse_id: u32, owner_entity_id: u32, pos: DVec3, posture: NpcPosture, destroyed_zones_mask: u8, lifetime_s: f32, event_seq: u16 }` (server-tracked `60 s` corpse subject to post-mortem track crush, shell hit, and blast scatter → emits `CorpsePostMortemUpdate 0x2C`).
  - Fall-damage tracker (`LastVerticalVelocity` component, `v_impact > 8.5 m/s` → `DamageCause::Fall` split across `LeftLeg`/`RightLeg`).
  - Full `0x28..0x2C` client packet handlers + `MedicalDetailedState (0x28)`, `MedicalInspectSnapshot (0x29)`, `MedicalSessionAck (0x2A)`, `PeerMedicalVisualSync (0x2B)` broadcasters.
  - `/s0 med <self|npc> <light_bleed|heavy_bleed|fracture|shrapnel|burn|blackout|knockdown|tox|dehydrate|starve|heal> [zone] [severity]` OP command.

- [ ] **Step 1: Write failing integration tests in `crates/sector0_server/tests/medical_server_e2e.rs`**

Pin **Review Focus #1, #2, #3, #5**:
- `inbound_session_and_commit_heals_bleed_consumes_item_and_emits_detailed_state`: full flow `MedicalSessionRequest` → `MedicalSessionAck::Accepted` → `MedicalActionCommit` → `MedicalDetailedState` + `PeerMedicalVisualSync`.
- `medic_moving_beyond_2_5m_or_disconnecting_cancels_session_and_releases_lock`: *(Review Focus #1)* verifies `MedicalSessionAck::Cancelled` and immediate lock availability.
- `enclosed_vehicle_fire_or_knockout_cancels_active_medical_session`: verifies cab hazard / `FLAG_FIRE_ACTIVE` aborts active session.
- `respawn_after_3s_resets_medical_and_postmortem_corpse_crush_leaves_live_player_untouched`: *(Review Focus #5)* player dies → spawns `PlayerCorpseEntity` → rejects `0x2C` at `1.5 s` → accepts `0x2C` at `3.5 s` (resets `max_hp_cap`, `energy = 100`, `hydration = 100`, teleports to spawn) → tank track runs over old `PlayerCorpseEntity` → emits `CorpsePostMortemUpdate (DeadCrushed)` while live respawned player stays at `440 HP` at spawn.
- `fall_damage_over_8_5_mps_fractures_legs_and_sprinting_blacked_leg_drains_hp`: verifies vertical drop damage & `0 HP` leg sprint drain.

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p sector0_server --test medical_server_e2e`
Expected: FAIL with missing handlers/components.

- [ ] **Step 3: Implement server medical pipeline, damage routing across plugins, `PlayerCorpseEntity`, and `/s0 med`**

Update every `PlayerMedicalDamageEvent` emitter in `ballistics_plugin.rs`, `destruct_plugin.rs`, `vehicle_plugin.rs`, and `commands.rs` to supply `AnatomicalHit` + `DamageCause` + `caliber_mm`/`overpressure_kpa`/`blast_dist_m`. Wire `PlayerCorpseEntity` track-crush check in `vehicle_plugin.rs` and blast/shell check in `destruct_plugin.rs` / `ballistics_plugin.rs`. Clamp `KnockedDown` players safely against solid voxels on recovery so they never clip into walls.

- [ ] **Step 4: Run full server test suite to verify pass**

Run: `cargo test -p sector0_server; cargo clippy -p sector0_server --all-targets -- -D warnings`
Expected: PASS, 0 warnings.

- [ ] **Step 5: Commit**

```powershell
git add crates/sector0_server
git commit -m "feat(server): wire anatomical damage, medical sessions, knockdown, respawn, and post-mortem corpses"
```

---

### Task 7: Unified `PlayerMedicalState` & Strict Dismemberment on `RagdollNpc`

**Files:**
- Modify: `crates/sector0_server/src/npc_plugin.rs`
- Modify: `crates/sector0_server/src/medical_plugin.rs` (NPC target lookup for `0x28..0x2B`)
- Test: `crates/sector0_server/tests/npc_medical_e2e.rs`

**Interfaces:**
- Consumes: `PlayerMedicalState`, `apply_anatomical_damage`, `step_physiology`, `classify_unified_dismemberment`, `TreatmentLedger`.
- Produces: `RagdollNpc.medical: PlayerMedicalState` (replacing flat `hp: f32`), `npc_is_downed()`, `[F]` inspect/treat support for `TargetRef::RagdollNpc(npc_id)`, unified strict dismemberment threshold on `Alive`/`KnockedDown`/`Downed`/`Dead` NPCs.

- [ ] **Step 1: Write failing tests in `crates/sector0_server/tests/npc_medical_e2e.rs` (and update old permissive gore tests in `npc_plugin.rs`)**

- `npc_takes_anatomical_shrapnel_bleeds_and_is_healed_via_medical_session`: shrapnel wounds NPC `RightArm` → `MedicalInspectQuery (RagdollNpc)` returns `MedicalInspectSnapshot` showing `LightBleed`/`LodgedShrapnel` → player commits bandage/CMS → NPC heals.
- `npc_downed_can_be_revived_by_player_ifak_or_adrenaline`: NPC `Thorax` hits `0 HP` → enters `Downed` (`30 s`) → player stops bleed + commits `IfakReviveTick` → NPC returns to `Standing` (`Alive`).
- `npc_uses_strict_player_dismemberment_alive_knockeddown_and_postmortem`: `12.7 mm` kill yields `DeadIntact` (zero severed limbs); `30 mm` shell or `TrackCrush` on `KnockedDown`/`DeadIntact` NPC yields `DeadTornOpen`/`DeadCrushed`.

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p sector0_server --test npc_medical_e2e`
Expected: FAIL (`RagdollNpc` still uses flat `hp` and permissive gore).

- [ ] **Step 3: Refactor `npc_plugin.rs` to own `PlayerMedicalState` and unified strict dismemberment**

Replace `RagdollNpc::hp` with `pub medical: PlayerMedicalState`, route `apply_projectile_hit_to_npc`, `apply_shrapnel_hit_to_npc`, `apply_blast_splash_to_npc`, `apply_backblast_to_npc`, and track crush through `sector0_medical`, update `npc_plugin.rs` inline unit tests to reflect the unified strict threshold (`>= 30 mm` / `5×` overkill / `600 kPa` / `TrackCrush`), and connect `medical_plugin.rs` to read/write `RagdollNpc.medical` for `TargetRef::RagdollNpc`.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test -p sector0_server; cargo clippy --workspace --all-targets -- -D warnings`
Expected: PASS, 0 warnings.

- [ ] **Step 5: Commit**

```powershell
git add crates/sector0_server/src/npc_plugin.rs crates/sector0_server/src/medical_plugin.rs crates/sector0_server/tests/npc_medical_e2e.rs
git commit -m "feat(npc): unify RagdollNpc onto 7-zone PlayerMedicalState and strict dismemberment"
```

---

## Phase 3: 3D Blockbench Voxel Assets (16 Items + 6 Overlays) & Asset Registry

### Task 8: 16 Medical/Provision 3D Models, 6 Body Overlays, Item Icons & `MedicalAssetRegistry`

**Files:**
- Create: `assets/medical/{field_plaster,aseptic_bandage,tourniquet_cat,alu_splint,ifak_medkit,cms_kit,analgin_blister,charcoal_blister,adrenaline_syringe,morphine_syringe}/<id>.{bbmodel,geo.json,animation.json,png}`
- Create: `assets/medical/_overlays/{wound_shrapnel_shard,applied_plaster,applied_bandage_wrap,applied_tourniquet,applied_splint,applied_tamponade_pad}.{bbmodel,geo.json,png}`
- Create: `assets/provisions/{canteen_water,water_bottle,mre_ration,tushonka_can,ration_bar,energy_drink}/<id>.{bbmodel,geo.json,animation.json,png}`
- Create: `client/src/main/resources/assets/sector0/{items,models/item,textures/item}/<16 ids>.*`
- Create: `client/src/main/java/com/sector0/client/medical/MedicalAssetRegistry.java`
- Modify: `client/build.gradle` (copy `assets/medical` → `assets/sector0/medical_models` and `assets/provisions` → `assets/sector0/provisions_models`, excluding `**/*.bbmodel`)
- Modify: `client/src/main/resources/assets/sector0/lang/{ru_ru.json,en_us.json}`
- Test: `client/src/test/java/com/sector0/client/medical/MedicalAssetRegistryTest.java`

**Interfaces:**
- Consumes: `GeoModelLoader`, `EquipmentAssetRegistry.ITEM_TAG_KEY`.
- Produces:
  - `MedicalAssetRegistry` with `getMedical(id)`, `getProvision(id)`, `getOverlay(id)`, `tryGetByItemId(id)`, `isMedicalItem(id)`, `isProvisionItem(id)`, `readCharges(ItemStack)`, `readMaxCharges(ItemStack)`, `readBlisterMask(ItemStack)`.
  - `MedicalAssetRegistry.GeoAnimationSet` parser for `.animation.json` bone rotation/position/scale keyframes.

- [ ] **Step 1: Write failing asset contract test in `MedicalAssetRegistryTest.java`**

Assert that every single one of the **16 items + 6 overlays** loads from classpath via `MedicalAssetRegistry`, parses cleanly with `GeoModelLoader`, has valid non-empty PNG textures, contains every required bone name from spec §5.2–5.3 (e.g. `peel_wing_l/r`, `roll_core`, `windlass_rod`, `forceps_l/r`, `cell_1..6`, `plunger`, `liquid_col`, `cap`, `tear_strip`, `pull_ring`), and loads all declared `.animation.json` clips with finite keyframes.

- [ ] **Step 2: Run test to verify failure**

Run: `cd client; .\gradlew.bat test --tests com.sector0.client.medical.MedicalAssetRegistryTest --no-daemon`
Expected: FAIL with missing `MedicalAssetRegistry` and assets.

- [ ] **Step 3: Build all 22 voxel models/textures/animations via Blockbench MCP (using `blockbench-mcp-modeling` skill) + implement `MedicalAssetRegistry.java`, `build.gradle`, and `lang/*.json`**

Build each model strictly to spec §5.1–5.3 dimensions (`16 u = 1 m`, `1 px/u`, muted military Sector-0 palette, `check_model` zero Z-fighting/UV holes), export `.bbmodel`, `.geo.json`, `.animation.json`, `.png`, generate matching `items/<id>.json` + `models/item/<id>.json`, add `ru_ru.json`/`en_us.json` translations for all 16 items and UI strings, and implement `MedicalAssetRegistry`.

- [ ] **Step 4: Run test to verify pass**

Run: `cd client; .\gradlew.bat test --tests com.sector0.client.medical.MedicalAssetRegistryTest --no-daemon`
Expected: PASS — all 22 models, textures, bone trees, and animation clips verified.

- [ ] **Step 5: Commit**

```powershell
git add assets/medical assets/provisions client/build.gradle client/src/main/java/com/sector0/client/medical/MedicalAssetRegistry.java client/src/main/resources/assets/sector0 client/src/test/java/com/sector0/client/medical/MedicalAssetRegistryTest.java
git commit -m "feat(assets): add 16 medical/provision 3D models, 6 body overlays, and MedicalAssetRegistry"
```

---

## Phase 4: Unified PBD Ragdoll (`HumanoidRagdollSolver`), Knockdown Camera & Death Screen

### Task 9: Unified `HumanoidRagdollSolver` (Players + NPCs), Limp/Knockdown Camera & Death/Respawn Overlay

**Files:**
- Create: `client/src/main/java/com/sector0/client/vfx/HumanoidRagdollSolver.java`
- Create: `client/src/main/java/com/sector0/client/medical/ui/MedicalDeathOverlay.java`
- Modify: `client/src/main/java/com/sector0/client/vfx/RagdollNpcManager.java`
- Modify: `client/src/main/java/com/sector0/client/vfx/Sector0VfxRenderer.java`
- Modify: `client/src/main/java/com/sector0/client/vfx/Sector0ParticleEmitter.java`
- Modify: `client/src/main/java/com/sector0/client/mixin/CameraMixin.java`
- Modify: `client/src/main/java/com/sector0/client/mixin/AvatarRendererMixin.java`
- Modify: `client/src/main/java/com/sector0/client/mixin/KeyboardInputMixin.java`
- Modify: `client/src/main/java/com/sector0/client/state/ClientWorldState.java`
- Modify: `client/src/main/java/com/sector0/client/Sector0ClientMod.java`
- Delete: `client/src/main/java/com/sector0/client/vfx/CorpseRagdollPool.java`
- Test: `client/src/test/java/com/sector0/client/vfx/HumanoidRagdollSolverTest.java`

**Interfaces:**
- Consumes: `MedicalDetailedState (0x28)`, `PeerMedicalVisualSync (0x2B)`, `CorpsePostMortemUpdate (0x2C)`, `CorpseRagdoll (0x0B)`, `MedicalRespawnRequest (0x2C)`.
- Produces:
  - `HumanoidRagdollSolver` (shared 7-node PBD solver supporting both `RagdollNpc` uniform detail boxes and player live skin `Identifier` + `boolean slim`).
  - `HumanoidRagdollSolver.HeadCameraSample { x, y, z, yawDeg, pitchDeg, rollDeg }` (clamped `|rollDeg| <= 55.0f`).
  - `CameraMixin` procedural Tarkov limp offset (`computeLimpCameraOffset(limpMode, walkDist, painkillerSuppressed)`) + `VomitBend` pitch (`+32°` over `1.8 s`) + knockdown head-node tracking.
  - `MedicalDeathOverlay` (`3.0 s` countdown watching ragdoll → clickable `[Возродиться]` button sending `MedicalRespawnRequest`).

- [ ] **Step 1: Write failing unit tests in `HumanoidRagdollSolverTest.java`**

Pin spec values & **Review Focus #5**:
- `player_knockdown_head_camera_roll_clamped_and_recovers_to_standing`: PBD impulse `[8, 2, 0]` produces finite `HeadCameraSample` with `|rollDeg| <= 55.0f` and transitions cleanly through `GettingUp`.
- `postmortem_corpse_update_crushes_expired_safe_and_isolates_live_player`: *(Review Focus #5)* `applyPostMortemUpdate(corpseId, DeadCrushed, ...)` crushes matching corpse without touching live player pose; unknown/expired `corpseId` is a safe no-op.
- `limp_camera_offset_asymmetric_single_leg_vs_symmetric_both_legs`: `SingleLeg` dips `eyeY -0.14 m`, `roll ±3.8°`, `pitch +2.4°` only on injured stride half-cycle; `BothLegs` dips `eyeY -0.18 m`, `roll ±4.5°` every stride; active strong painkiller suppresses mechanical limp roll.
- `death_overlay_enables_respawn_button_only_after_3_seconds`: button disabled at `deathElapsedS = 2.5f`, enabled at `3.0f` and emits `MedicalRespawnRequest`.

- [ ] **Step 2: Run test to verify failure**

Run: `cd client; .\gradlew.bat test --tests com.sector0.client.vfx.HumanoidRagdollSolverTest --no-daemon`
Expected: FAIL with missing `HumanoidRagdollSolver` and `MedicalDeathOverlay`.

- [ ] **Step 3: Extract `HumanoidRagdollSolver`, wire player knockdown/corpse/limp/vomit camera, replace `CorpseRagdollPool`, and add `MedicalDeathOverlay`**

Extract the 7-node PBD step/constraint/crush/sever logic from `RagdollNpcManager` into `HumanoidRagdollSolver`; hide vanilla player mesh in `AvatarRendererMixin` while `KnockedDown`/`GettingUp`/`Dead`; lock movement in `KeyboardInputMixin` while `KnockedDown`/`GettingUp`/`Dead`; register `0x28`, `0x2B`, `0x2C` handlers in `Sector0ClientMod` & `ClientWorldState`; remove `CorpseRagdollPool.java`.

- [ ] **Step 4: Run client tests to verify pass**

Run: `cd client; .\gradlew.bat test --no-daemon`
Expected: PASS (all existing + new client unit tests).

- [ ] **Step 5: Commit**

```powershell
git add client/src/main/java client/src/test/java
git commit -m "feat(client): unify PBD ragdoll for players/NPCs, limp/knockdown camera, and respawn screen"
```

---

## Phase 5: 3D PiP Inspection Screen, Side Tray Drag-and-Drop, 7 Minigames & Callout Hints

### Task 10: `MedicalClientState`, `MedicalInspectionPipRenderer`, `DragDropTrayWidget` & `MedicalCalloutRenderer`

**Files:**
- Create: `client/src/main/java/com/sector0/client/medical/MedicalClientState.java`
- Create: `client/src/main/java/com/sector0/client/medical/MedicalHintProfile.java`
- Create: `client/src/main/java/com/sector0/client/medical/ui/MedicalInspectionPipRenderer.java`
- Create: `client/src/main/java/com/sector0/client/medical/ui/DragDropTrayWidget.java`
- Create: `client/src/main/java/com/sector0/client/medical/ui/MedicalCalloutRenderer.java`
- Modify: `client/src/main/java/com/sector0/client/Sector0ClientMod.java` (register `MedicalInspectionPipRenderer` with `PictureInPictureRendererRegistry`)
- Test: `client/src/test/java/com/sector0/client/medical/ui/MedicalPipAndTrayTest.java`

**Interfaces:**
- Consumes: `MedicalAssetRegistry`, `MedicalDetailedState`, `MedicalInspectSnapshot`, `TacticalRadioPipRenderer` orthographic projection conventions.
- Produces:
  - `MedicalClientState` (stores latest self `MedicalDetailedState`, inspected target `MedicalInspectSnapshot`, active session ack, peer visual map).
  - `MedicalHintProfile` (JSON persistence at `config/sector0_med_hints.json` tracking first-seen item callouts and per-procedure tutorial count `<= 2`).
  - `MedicalInspectionPipRenderer` (RenderPearl `PictureInPictureRenderer<MedicalPipState>` rendering 3D armor-less character skin `wide`/`slim`, procedural limp/pain/downed pose, smooth limb zoom, drawn pixel-art wound effects at `(side, u, v)`, 6 3D body overlays, active 3D tool model, and Z-ordered hit-testing enforcing `>= 16×16 px` screen hitboxes).
  - `DragDropTrayWidget` (reusable 3-tab side tray `Травмы | Препараты | Еда`, inventory scan `0..35`, drag-and-drop ghost + click-to-arm, compatibility highlight against selected zone's wounds).
  - `MedicalCalloutRenderer` (MLRS `renderVehicleCallout`-style dark-glass anchored speech bubble with triangle pointer for hover diagnosis tooltips, first-time held-item clouds, and minigame step cues).

- [ ] **Step 1: Write failing tests in `MedicalPipAndTrayTest.java`**

- `wound_hitbox_projection_enforces_minimum_16px_target_and_z_ordering`: front wound beats back-face wound; projected hitbox width/height `>= 16.0f`.
- `drag_drop_tray_filters_tabs_and_highlights_compatible_items_for_zone`: `HeavyBleed` on `LeftLeg` highlights `tourniquet_cat`; `HeavyBleed` on `Thorax` highlights `aseptic_bandage` & `ifak_medkit` (NOT `tourniquet_cat`); in enclosed cab, `alu_splint` on leg and `cms_kit` are marked disabled with cramped-cab tooltip.
- `hint_profile_shows_first_pickup_once_and_minigame_hints_twice`: persists & reloads cleanly without throwing on corrupt JSON.

- [ ] **Step 2: Run test to verify failure**

Run: `cd client; .\gradlew.bat test --tests com.sector0.client.medical.ui.MedicalPipAndTrayTest --no-daemon`
Expected: FAIL with missing classes.

- [ ] **Step 3: Implement `MedicalClientState`, `MedicalHintProfile`, `MedicalInspectionPipRenderer`, `DragDropTrayWidget`, and `MedicalCalloutRenderer`**

Follow `TacticalRadioPipRenderer`'s studio 3-point lighting and RenderPearl `EntityRenderPipelineVariant` pattern; build player body mesh programmatically from MC UV layout (`64×64` skin, `wide` 4px / `slim` 3px arms, armor layers explicitly omitted!). Register PiP renderer in `Sector0ClientMod`.

- [ ] **Step 4: Run test to verify pass**

Run: `cd client; .\gradlew.bat test --tests com.sector0.client.medical.ui.MedicalPipAndTrayTest --no-daemon`
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add client/src/main/java/com/sector0/client/medical client/src/main/java/com/sector0/client/Sector0ClientMod.java client/src/test/java/com/sector0/client/medical
git commit -m "feat(client): add 3D armor-less PiP renderer, drag-drop med tray, and MLRS-style callouts"
```

---

### Task 11: `MedicalInspectionScreen` & All 7 Tactile Minigames (Limb Zoom, Blister, Syringe, Ally `[F]`, Keybinds)

**Files:**
- Create: `client/src/main/java/com/sector0/client/medical/ui/LimbMinigameController.java`
- Create: `client/src/main/java/com/sector0/client/medical/ui/MedicalInspectionScreen.java`
- Create: `client/src/main/java/com/sector0/client/medical/ui/BlisterPackScreen.java`
- Create: `client/src/main/java/com/sector0/client/medical/ui/SyringeDoseScreen.java`
- Modify: `client/src/main/java/com/sector0/client/input/Sector0Keybinds.java`
- Modify: `client/src/main/java/com/sector0/client/mixin/KeyboardInputMixin.java`
- Modify: `client/src/main/java/com/sector0/client/hud/Sector0HudRenderer.java` (render `[F] Осмотреть / Оказать помощь` world callout & first-pickup held-item callout cloud)
- Test: `client/src/test/java/com/sector0/client/medical/ui/MedicalMinigamesTest.java`

**Interfaces:**
- Consumes: `MedicalInspectionPipRenderer`, `DragDropTrayWidget`, `MedicalCalloutRenderer`, `MedicalClientState`, `Sector0Network::send`, `0x28..0x2B`.
- Produces:
  - `Sector0Keybinds`: `key.sector0.medical_inspect` (`InputConstants.KEY_GRAVE`), RMB opening (`MedicalInspectionScreen` / `BlisterPackScreen` / `SyringeDoseScreen`), `[F]` raycast (`<= 2.5 m`) to living/`Downed` player or `RagdollNpc`.
  - `LimbMinigameController`: pure stateful gesture/progress solver for Plaster (`peel -> stick`), Bandage (spiral wrap + torso tamponade strokes), Tourniquet (loop + `3..5` ratchet turns + clip), Splint (align + `2..3` strap swipes), IFAK (continuous dab / `Downed` revive hold), CMS (smooth forceps pull out — jerks trigger pain warning + partial slip — then `3..5` stapler clicks).
  - `BlisterPackScreen`: 3D blister cell click selection (`1..3` remembered, risk callout) + bottom **face-swallow button** → closes into 1P/3P swallow animation + sends `BlisterTake`.
  - `SyringeDoseScreen`: 3D syringe plunger drag/wheel (`0.25 / 0.50 / 0.75 / 1.00 ml`, toxicity risk band) + `[ВКОЛОТЬ]` (works standalone for self AND embedded inside `MedicalInspectionScreen` for ally/NPC limb injection!).
  - `KeyboardInputMixin` raw-GLFW passthrough: `0.55×` slow walk during `BlisterPackScreen` / `SyringeDoseScreen`; `0.0×` stationary during complex limb procedures, `Sprint`/`Jump` cancels session and closes screen.

- [ ] **Step 1: Write failing tests in `MedicalMinigamesTest.java`**

- `bandage_spiral_wrap_tracks_cross_limb_sweeps_and_emits_paced_commits`: mouse drags across limb advance wrap progress and emit `MedicalActionCommit (BandageWrapStep)` paced `>= 0.35 s`.
- `cms_forceps_smooth_pull_extracts_shrapnel_while_jerk_causes_slip`: excessive mouse velocity triggers slip warning; controlled pull completes `CmsExtract`, unlocking `CmsStaple`.
- `blister_remembers_selected_cells_and_commits_exact_count_on_face_click`: selecting 2 cells then clicking face icon emits `BlisterTake(param_u8 = 2)`.
- `syringe_dose_clamps_to_remaining_volume_and_supports_ally_target`: remaining `50` (`0.50 ml`) caps slider at `0.50 ml` and submits `SyringeInject(50)` for both self and ally targets.
- `sprint_or_jump_during_complex_minigame_cancels_session`: emits `MedicalSessionRequest(CancelProcedure)`.

- [ ] **Step 2: Run test to verify failure**

Run: `cd client; .\gradlew.bat test --tests com.sector0.client.medical.ui.MedicalMinigamesTest --no-daemon`
Expected: FAIL with missing minigame classes.

- [ ] **Step 3: Implement `LimbMinigameController`, `MedicalInspectionScreen`, `BlisterPackScreen`, `SyringeDoseScreen`, `Sector0Keybinds` routing, and `KeyboardInputMixin` passthrough**

Keep `MedicalInspectionScreen` open after completing one wound so the player can immediately drag a follow-up item (e.g. plaster → IFAK) from the side tray; allow seated tank crew to launch blister/syringe/provision consumption straight from the `Препараты`/`Еда` tabs.

- [ ] **Step 4: Run tests to verify pass**

Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.medical.*" --no-daemon`
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add client/src/main/java client/src/test/java
git commit -m "feat(client): add 3D medical inspection screen, all 7 tactile minigames, and ally [F] flow"
```

---

## Phase 6: 1P/3P Animations, Redesigned HUD, Standalone Shader & Audio

### Task 12: 1P/3P Provision & Medical Animations + Persistent World Dressings

**Files:**
- Create: `client/src/main/java/com/sector0/client/medical/MedicalPoseAnimator.java`
- Modify: `client/src/main/java/com/sector0/client/radio/EquipmentWorldRenderer.java`
- Modify: `client/src/main/java/com/sector0/client/mixin/AvatarRendererMixin.java`
- Modify: `client/src/main/java/com/sector0/client/mixin/GameRendererMixin.java`
- Modify: `client/src/main/java/com/sector0/client/input/Sector0Keybinds.java` (single-click / hold RMB provision loop sending `0x2A`)
- Test: `client/src/test/java/com/sector0/client/medical/MedicalPoseAnimatorTest.java`

**Interfaces:**
- Consumes: `MedicalAssetRegistry`, `MedicalClientState` (`PeerMedicalVisualSync 0x2B`), `ProvisionConsumeAction (0x2A)`.
- Produces:
  - `MedicalPoseAnimator`: evaluates 1P hand bone poses & 3P `HumanoidModel` arm/torso/head angles for `SelfBandage`, `SelfInject`, `SelfPills`, `SelfSurgery`, `SelfEatDrink`, `TreatAllyKneel` (facing `target_id`), `VomitBend`, and `LimpingWalk`.
  - 3D world attachment of persistent `DRESS_*` overlays (`applied_plaster`, `applied_bandage_wrap`, `applied_tourniquet`, `applied_splint`, `applied_tamponade_pad`) onto player limbs in `AvatarRendererMixin` (`Sector0EquipmentLayer`).
  - On-foot provision state machine: single `ПКМ` runs `open -> 1 portion -> close`; holding `ПКМ` loops portions until released or full (`100%`); `ЛКМ`/sprint cancels after current portion.

- [ ] **Step 1: Write failing tests in `MedicalPoseAnimatorTest.java`**

- `provision_single_rmb_commits_one_portion_while_hold_loops_and_sprint_cancels`: verifies exact `ProvisionConsumeAction` sequence (`Start -> CommitPortion -> Cancel/Complete`).
- `treat_ally_kneel_orients_arms_toward_target_and_vomit_pitches_torso_38_deg`: verifies finite bone transforms for `TreatAllyKneel`, `SelfBandage`, and `VomitBend`.

- [ ] **Step 2: Run test to verify failure**

Run: `cd client; .\gradlew.bat test --tests com.sector0.client.medical.MedicalPoseAnimatorTest --no-daemon`
Expected: FAIL with missing `MedicalPoseAnimator`.

- [ ] **Step 3: Implement `MedicalPoseAnimator`, extend `EquipmentWorldRenderer` & `AvatarRendererMixin` for 1P/3P meds/provisions and 3D world dressings, and hide 1P hand cleanly during `MedicalInspectionScreen` in `GameRendererMixin`**

- [ ] **Step 4: Run test to verify pass**

Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.medical.*" --no-daemon`
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add client/src/main/java client/src/test/java
git commit -m "feat(client): add 1P/3P medical & provision animations and world limb dressings"
```

---

### Task 13: Redesigned HUD (`HudMixin`), Standalone `s0_medical_fx.fsh` Post-Shader & Russian Audio

**Files:**
- Create: `client/src/main/java/com/sector0/client/render/MedicalShaderBridge.java`
- Create: `client/src/main/java/com/sector0/client/audio/MedicalAudioController.java`
- Create: `client/src/main/resources/assets/sector0/shaders/post/s0_medical_fx.fsh`
- Create: `client/src/main/resources/assets/sector0/post_effect/medical_fx.json`
- Create: `client/src/main/resources/assets/sector0/textures/vfx/capillaries_mask.png` (`256×256` NEAREST corner capillary web)
- Create: `client/src/main/resources/assets/sector0/textures/hud/med_icons.png` (`10×10` NEAREST status icon strip)
- Create: `client/src/main/resources/assets/sector0/sounds/med/voice/*.ogg` & `sounds/med/fx/*.ogg` (Russian voice cues + 19 tactile FX cues, `44100 Hz` mono Vorbis, `-16 LUFS`)
- Modify: `client/src/main/java/com/sector0/client/mixin/HudMixin.java` (always hide vanilla hearts, armor & food bars while keeping on-foot hotbar/crosshair)
- Modify: `client/src/main/java/com/sector0/client/mixin/PostPassMixin.java` (bind `MedicalShaderBridge` for passes declaring `MedicalFxData`)
- Modify: `client/src/main/java/com/sector0/client/mixin/GameRendererMixin.java` (chain `medical_fx` after `cinema_*` & `concussion` only when active)
- Modify: `client/src/main/java/com/sector0/client/hud/Sector0HudRenderer.java` (redesigned `52×96` doll with `max_hp_cap` hatching, status icons, Water/Energy bars, `0.38` healthy fade)
- Modify: `client/src/main/java/com/sector0/client/audio/Sector0AudioEngine.java` & `client/src/main/resources/assets/sector0/sounds.json`
- Test: `client/src/test/java/com/sector0/client/render/MedicalFxAndHudTest.java`

**Interfaces:**
- Consumes: `MedicalClientState`, `ConcussionAudioMixer.worldDuckGain()`, `OpticsState` (`FLIR`/`NVG` yield).
- Produces:
  - `MedicalShaderBridge` (`UNIFORM_BLOCK_NAME = "MedicalFxData"`, `UBO_SIZE_BYTES = 32`, `computeFxUniforms(MedicalDetailedState, flirOrNvgActive, timeSec)`).
  - `MedicalAudioController` (heartbeat BPM `65..145`, heavy breath loop, positional groans/coughs/vomit/limp grunts, 19 tactile FX triggers).

- [ ] **Step 1: Write failing tests in `MedicalFxAndHudTest.java`**

- `healthy_player_disables_medical_post_pass_zero_fbo_overhead`: `440 HP`, `energy 100`, `hydration 100`, zero pain/nausea/adrenaline → `isActive() == false`.
- `low_hp_scales_capillaries_and_tunnel_and_yields_to_flir`: at `110/440 HP` (`25%`) `lowHp01 > 0.6` and `tunnel01 > 0.4`; when `flirOrNvgActive == true`, color tint is scaled `0.25×` while tunnel/edge cues persist.
- `heartbeat_bpm_scales_from_65_to_145_with_low_hp_and_adrenaline`: verifies pitch/BPM bounds and zero NaN.
- `all_med_sound_events_exist_in_sounds_json_and_ogg_files`: verifies every registered `med.*` sound event resolves to a real `.ogg` resource.

- [ ] **Step 2: Run test to verify failure**

Run: `cd client; .\gradlew.bat test --tests com.sector0.client.render.MedicalFxAndHudTest --no-daemon`
Expected: FAIL with missing bridge, shader, and audio controller.

- [ ] **Step 3: Implement `HudMixin`, redesigned `renderMedicalHud`, `MedicalShaderBridge` + `s0_medical_fx.fsh` + `capillaries_mask.png`, and `MedicalAudioController` + `.ogg` assets**

Generate crisp pixel-art `capillaries_mask.png` and `med_icons.png` (NEAREST), generate/author Russian voice & tactile `.ogg` audio cues via ElevenLabs MCP (`creative_generate_speech` / sound synthesis normalized to `44100 Hz` mono `-16 LUFS` Vorbis), and wire `PostPassMixin` + `GameRendererMixin` without touching `Sector0ShaderData` or `cinema_*.json`.

- [ ] **Step 4: Run tests to verify pass**

Run: `cd client; .\gradlew.bat test --no-daemon`
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add client/src/main/java client/src/main/resources client/src/test/java
git commit -m "feat(client): add redesigned medical HUD, standalone s0_medical_fx shader, and Russian audio"
```

---

## Phase 7: End-to-End Verification & Live GPU QA

### Task 14: Full Build Verification, Edge-Case Hardening & Live GPU QA (`sector0-qa`)

**Files:**
- Modify: `crates/sector0_server/tests/medical_server_e2e.rs` (any edge-case regressions surfaced during QA)

**Interfaces:**
- Consumes: entire Rust server (`target/debug/sector0_server.exe`) and Java Fabric client (`client/build/libs/*.jar`).
- Produces: verified build + live GPU visual QA screenshots confirming every user-visible feature end-to-end.

- [ ] **Step 1: Run full Rust verification suite**

Run:
```powershell
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --bin sector0_server
```
Expected: ALL PASS with 0 warnings and 0 formatting diffs.

- [ ] **Step 2: Run full Java client test & jar build**

Run:
```powershell
cd client; .\gradlew.bat test jar --rerun-tasks --no-daemon
```
Expected: `BUILD SUCCESSFUL`.

- [ ] **Step 3: Execute Live GPU QA via `sector0-qa` MCP and inspect screenshots via `read_file`**

Run scripted QA scenarios with `Player375` (`qa_start_server` → `qa_spawn_client` → `qa_connect`):
1. `/s0 give_medkit` + hold `aseptic_bandage` → verify first-pickup MLRS-style callout cloud & vanilla hearts/hunger hidden + new HUD visible.
2. `/s0 med self light_bleed right_arm 0.4` + `/s0 med self shrapnel right_arm` → open `~` (`MedicalInspectionScreen`) → screenshot full 3D armor-less body with drawn wound effects + hover callout → zoom into `right_arm` → verify side tray drag-and-drop, plaster/bandage wrap, and CMS extraction.
3. `/s0 med self fracture left_leg` → walk → verify asymmetric limp camera + HUD icon; add second leg fracture → verify heavy `0.32×` limp.
4. Open `analgin_blister` (select 2–3 pills → face icon) and `adrenaline_syringe` (dial dose → inject) → push toxicity `>= 0.78` → verify nausea waves + vomit bend + charcoal recovery.
5. `/s0 med self blackout left_arm` + `/s0 med self blackout right_arm` + `/s0 med self blackout stomach` + `/s0 med self heavy_bleed left_leg` → screenshot `s0_medical_fx.fsh` corner capillaries + tunnel vision (both with shaders `OFF` and `HIGH`).
6. `/s0 med npc heavy_bleed left_leg` → look at proving-ground `RagdollNpc` → verify `[F]` callout, inspect NPC body, apply `tourniquet_cat` & syringe.
7. Board `m1a2_sepv3_abrams` → open `~` → verify `Препараты`/`Еда` tabs work inside enclosed cab while `cms_kit` / leg `alu_splint` show cramped-cab rejection.
8. Trigger knockdown (`/s0 med self knockdown`) and death → verify PBD ragdoll, `3.0 s` countdown, `[Возродиться]` reset, and post-mortem tank track crush on corpse.
9. Call `qa_stop_client` and `qa_stop_server` cleanly.

- [ ] **Step 4: Fix any issues found during QA, re-run Steps 1–2, and commit final polish**

```powershell
git status --short
# stage only task files, never git add -A
```
Expected: Clean passing checks across Rust, Java, and live GPU QA.
