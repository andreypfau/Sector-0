# Abrams Realism Overhaul & Data-Driven Multi-Tank Prep (M2A–M2D) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Implement all approved review fixes (1.1–1.6 + P0-1..P0-7) and deep War Thunder / Tarkov tank mechanics, VFX, optics, and accented Russian crew audio cleanly on **M1A2 SEPv3 Abrams first** in a 100% data-driven way so T-90M, Leopard 2A7V, T-72B3, and T-55AM plug in afterward with zero code duplication.

**Architecture:** All new vehicle traits (`engine_kind`, `can_neutral_steer`, `nation`, `reticle_style`, `flir_gen`, `has_ess`, `has_ir_spotlight`, `rcws_stabilized`, `is_ready_rack`, `mag_capacity`/`reserve_ammo`/`mag_reload_s`, `ModuleKind::CannonBarrel`/`Optics`) live in `sector0_data` with backward-compatible `#[serde(default)]` fallbacks. A single synchronized `sector0:v1` protocol extension carries all new authoritative state (`per_slot_ammo`, `loaded_ammo_slot`, `mg_mag_ammo`, `mg_reserve_ammo`, `era_depleted_mask`, `repair_progress`, `lrf_zero_m`, `commander_aim_world`, `VehicleHitDecal`, `CrewVoiceEvent`, `BarrelContactFeedback`) between the pure Rust simulation crates (`sector0_vehicle_physics`, `sector0_ballistics`, `sector0_server`) and the thin Fabric `26.4-snapshot-7` Java client.

**Tech Stack:** Rust `nightly-2026-09-02` (Bevy ECS on pinned `PfauLabs/mcrs`, zero fork), Java 25 / Fabric Loom `1.19.7` (`26.4-snapshot-7`), ElevenLabs SFX + TTS (`eleven_text_to_sound_v3`, `eleven_v3`), `ffmpeg` (44.1 kHz mono Vorbis), `sector0-qa` GPU MCP harness.

**Spec:** [2026-12-06-tank-roster-and-mechanics-spec.md](../specs/2026-12-06-tank-roster-and-mechanics-spec.md) + user review approvals (2026-12-06).

## Global Constraints

- Zero fork of `PfauLabs/mcrs` and zero new external crate/Maven dependencies.
- Preserve Minecraft voxel/pixel art aesthetic across all decals, particles, reticles, and barrel rupture geometry.
- **Abrams first:** every mechanic is built, unit-tested, E2E-tested, and live-QA-verified on `m1a2_sepv3_abrams` before activating the 4 additional tanks (while keeping all engine code 100% data-driven and free of Abrams hardcodes).
- Never stage, modify, or revert uncommitted Blockbench models/docs belonging to parallel work in `assets/vehicles/{leopard_2a7v,t55am,t72b3,t90m_proryv}` or `assets/vehicles/m1a2_sepv3_abrams/*.bbmodel`.
- Keep all pure physics, ballistics, and damage logic inside Rust crates (`crates/sector0_*`); Fabric Java client remains strictly presentation + input.
- Every task ends with `cargo fmt --all`, `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, and `.\gradlew.bat test jar --rerun-tasks --no-daemon`.

## Review Focus

- **Partial ammo / empty slot switching:** switching to a shell slot with `0` remaining rounds must never freeze reload or fire a phantom round; server auto-selects the next non-empty slot or reports empty cleanly.
- **Interrupted field repair & simultaneous knockout:** moving (`throttle`/`steer`), taking lethal knockout, or exiting while `R` field repair is active cancels repair cleanly without partially leaking infinite HP or locking controls.
- **Long/short hull & barrel geometries across tanks:** Leopard 2A7V's long `L/55A1` barrel must have continuous collision from mantlet to muzzle (no `muzzle + 60` gap), and low-hull tanks (`t90m_proryv`, `t72b3`, `t55am`) must compute walking deck heights from spec geometry without floating players.
- **LRF FCS zeroing on invalid/sky/smoke targets:** pressing `V` at open sky, through FLIR-blocking smoke, or with destroyed `Optics` must never produce `NaN` elevation, must cap/clear zeroing safely, and must reset/recompute drop when switching between high-velocity APFSDS and slow HE.
- **Destroyed barrel & breached ERA edge cases:** firing repeatedly with a ruptured barrel (`hp == 0`) or shooting already-depleted ERA (`era_charges == 0`) must never underflow counters, divide by zero, or double-spawn ERA detachment debris.

---

## Milestone M2A — Multi-Tank Data Prep, Single Protocol Extension, Honest Reload, MG Belts, APHE/HE Overpressure & LRF FCS Zeroing

### Task 1: Backward-Compatible `sector0_data` Schema & Multi-Vehicle Prep (P0-1..P0-6 + Review 1.1–1.6)

**Files:**
- Modify: `crates/sector0_data/src/vehicle.rs`
- Modify: `crates/sector0_data/src/armor.rs`
- Modify: `crates/sector0_data/src/validate.rs`
- Modify: `assets/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.sector0.json`
- Modify: `client/src/main/java/com/sector0/client/model/VehicleSpec.java`
- Test: `crates/sector0_data/tests/abrams_pack.rs`

**Interfaces:**
- Produces in `sector0_data`:
  - `EngineKind { Turbine, Diesel }` (default `Diesel`; Abrams sets `turbine`)
  - `NationId { Usa, Ru, De }` (default `Usa`)
  - `ReticleStyle { NatoAbrams, NatoLeopard, RuSosna, RuTshsm }` (default `NatoAbrams`)
  - `ModuleKind::{CannonBarrel, Optics}` added to `ModuleKind`
  - `ModuleBoxDef::is_ready_rack: bool` (default `false`)
  - `MobilitySpec::{engine_kind: EngineKind, can_neutral_steer: bool, has_ess: bool}` (defaults `Diesel`, `true`, `false`; Abrams sets `turbine`, `true`, `true` for VEESS)
  - `TurretDef::rcws_stabilized: bool` (default `true`)
  - `OpticDef::{flir_gen: u8, reticle_style: ReticleStyle, has_ir_spotlight: bool}` (defaults `3` if `has_flir` else `0`, `NatoAbrams`, `false`)
  - `WeaponMountDef::{mag_capacity: u16, reserve_ammo: u16, mag_reload_s: f32, default_shell_weights: Vec<u16>}` (defaults `0`, `0`, `0.0`, empty; Abrams M240 Coax: `200 / 2000 / 5.5s`, CROWS M2HB: `100 / 400 / 6.0s`; Abrams 120mm weights `[24, 10, 8]`)
  - `VehicleSpec::nation: NationId`
- Mirrors identical optional fields with matching defaults in Java `VehicleSpec.java`.

- [ ] **Step 1: Write failing `sector0_data` validation tests** in `crates/sector0_data/tests/abrams_pack.rs`:
  - `parses_multi_tank_optional_fields_and_defaults`: verifies minimal JSON without new fields parses cleanly with defaults, while Abrams JSON parses `nation == Usa`, `engine_kind == Turbine`, `has_ess == true`, `CannonBarrel` + `Optics` modules, and MG `mag_capacity > 0`.
- [ ] **Step 2: Run `cargo test -p sector0_data`** — verify FAIL (missing fields/variants).
- [ ] **Step 3: Extend `vehicle.rs`, `armor.rs`, `validate.rs`, `m1a2_sepv3_abrams.sector0.json`, and Java `VehicleSpec.java`:**
  - Add `CannonBarrel` (`barrel_tube`, attached to `barrel`, `hp: 150.0`) and `Optics` (`gunner_optics`, attached to `turret`, `hp: 80.0`) module boxes to `m1a2_sepv3_abrams.sector0.json`, plus `nation: "usa"`, `engine_kind: "turbine"`, `has_ess: true`, `flir_gen: 3`, `reticle_style: "nato_abrams"`, `is_ready_rack: true` on `bustle_ammo`, and Coax/CROWS belt capacities.
  - Validate `mag_reload_s >= 0`, `flir_gen <= 3`, `CannonBarrel`/`Optics` bone existence in `validate.rs`.
- [ ] **Step 4: Run `cargo test -p sector0_data` and `.\gradlew.bat test --tests "*AssetPackagingTest"`** — verify PASS.
- [ ] **Step 5: Commit Task 1.**

---

### Task 2: Single Synchronized `sector0:v1` Protocol Extension (Rust + Java Codec Parity)

**Files:**
- Modify: `crates/sector0_protocol/src/messages.rs`
- Modify: `crates/sector0_protocol/src/codec.rs`
- Modify: `crates/sector0_protocol/tests/wire_roundtrip.rs`
- Modify: `client/src/main/java/com/sector0/client/protocol/Sector0Flags.java`
- Modify: `client/src/main/java/com/sector0/client/protocol/Sector0Messages.java`
- Modify: `client/src/main/java/com/sector0/client/protocol/Sector0Codec.java`
- Modify: `client/src/test/java/com/sector0/client/protocol/Sector0CodecTest.java`

**Interfaces:**
- Produces wire flags in `Sector0Flags` / `messages.rs`:
  - `FLAG_ESS_ACTIVE = 1 << 8`
  - `FLAG_REPAIRING = 1 << 9`
  - `FLAG_BARREL_RUPTURED = 1 << 10`
  - `FLAG_OPTICS_DAMAGED = 1 << 11`
  - `FLAG_IR_SPOTLIGHT = 1 << 12`
  - `FLAG_HUNTER_KILLER = 1 << 13`
- Extends `VehicleInputMsg`:
  - `repair_requested: bool`, `ess_on: bool`, `ir_spotlight_on: bool`, `hunter_killer_active: bool`, `commander_slew_requested: bool`, `commander_aim_world: [f32; 3]`
- Extends `VehicleStateMsg`:
  - `loaded_ammo_slot: u8` (actual shell currently in breech vs `selected_ammo_slot` queued next!)
  - `per_slot_ammo: Vec<u16>` (capped `<= 8`)
  - `mg_mag_ammo: Vec<u16>`, `mg_reserve_ammo: Vec<u16>`, `mg_reload_progress: Vec<f32>` (one entry per weapon, capped `<= 8`)
  - `era_depleted_mask: u32` (bit `i` = `i`-th ERA plate in `spec.armor_plates` spent)
  - `repair_progress: f32` (`0.0..=1.0`, `0.0` when idle)
  - `lrf_zero_m: Option<f32>` (active FCS ballistic zeroing range)
- Adds compact server messages:
  - `ServerMessage::VehicleHitDecal(VehicleHitDecalMsg { vehicle_id, parent_bone, local_pos: [f32; 3], local_normal: [f32; 3], caliber_mm, kind: ImpactKind })`
  - `ServerMessage::VehicleCue(VehicleCueMsg { vehicle_id, kind: VehicleCueKind, pos: [f64; 3], intensity: f32 })` where `VehicleCueKind` covers `BarrelBlockThud`, `EraDetonate`, `TrackSnap`, `ConcussionNonPen`, `CookoffPop`, `CrewVoice(CrewVoiceKind)` (`Penetration`, `Ricochet`, `NonPen`, `TargetDestroyed`, `Loaded`, `TrackBroken`, `FireAlert`, `BarrelDamaged`, `RangeMeasured`, `RepairStarted`, `RepairDone`)
- Extends `XRayHitMsg`:
  - `aphe_burst_point: Option<[f32; 3]>` (hull-local detonation center for 3D spherical APHE blast visual)
  - `overpressure_kill: bool`

- [ ] **Step 1: Add Rust roundtrip & Java golden-byte tests** covering all extended fields, new messages, and invalid/oversized/NaN rejection in `wire_roundtrip.rs` and `Sector0CodecTest.java`.
- [ ] **Step 2: Run `cargo test -p sector0_protocol` and `.\gradlew.bat test --tests "*Sector0CodecTest"`** — verify FAIL.
- [ ] **Step 3: Implement Rust & Java codec changes in lockstep** (preserve exact big-endian tag/varint ordering and strict `MAX_*` bounds).
- [ ] **Step 4: Run `cargo test -p sector0_protocol` and `.\gradlew.bat test --tests "*Sector0CodecTest"`** — verify PASS.
- [ ] **Step 5: Commit Task 2.**

---

### Task 3: Pure-Rust Ballistics & Physics Core — APHE Internal Blast, HE Overpressure, Ready-Rack/Loader Fix, Diesel/Neutral-Steer & Unstabilized RCWS

**Files:**
- Modify: `crates/sector0_ballistics/src/damage.rs`
- Modify: `crates/sector0_ballistics/src/xray.rs`
- Modify: `crates/sector0_ballistics/tests/war_thunder_ballistics.rs`
- Modify: `crates/sector0_vehicle_physics/src/chassis.rs`
- Modify: `crates/sector0_vehicle_physics/src/turret.rs`
- Modify: `crates/sector0_vehicle_physics/tests/abrams_physics.rs`

**Interfaces:**
- Produces in `sector0_ballistics`:
  - `VehicleDamageState::firepower_factors()` checks `has_loader_seat` (`P0-3`: no `×2.0` reload penalty on 3-crew autoloader tanks!), tracks `barrel_hp_ratio`, `barrel_ruptured`, `optics_damaged`, and `era_depleted_mask() -> u32`.
  - `VehicleDamageState::consume_main_ammo_for_slot(slot: usize) -> Option<String>` drains per-slot shell count AND decrements ready-rack first (`is_ready_rack == true`, falling back to bustle/hull).
  - `resolve_armor_hit(...)`:
    - **`ShellKind::Aphe`:** after piercing main armor, travels `0.75 m` along penetration vector inside the vehicle, sets `xray.aphe_burst_point = Some(burst_local)`, and casts 360° spherical internal fragmentation rays damaging nearby crew & modules.
    - **HE Overpressure:** `ShellKind::He` with `explosive_mass_kg >= 1.5` that penetrates OR detonates against a plate with effective thickness `<= 50 mm` (roof, cupola, thin deck) triggers interior overpressure wave knocking out interior crew (`overpressure_kill = true`, `xray.overpressure_kill = true`).
    - **Barrel & Optics hits:** hitting `ModuleKind::CannonBarrel` reduces barrel HP (at `0 HP` sets `FLAG_BARREL_RUPTURED`); hitting `ModuleKind::Optics` sets `FLAG_OPTICS_DAMAGED`.
    - **ERA detonation reporting:** records depleted plate index bit in `era_depleted_mask` and returns `era_detonated_pos: Option<DVec3>` in `HitOutcome`.
- Produces in `sector0_vehicle_physics`:
  - `step_chassis(...)`: `EngineKind::Diesel` removes jet-turbine spool delay (snappy torque response + higher RPM spike on shift) vs `EngineKind::Turbine`; `can_neutral_steer == false` disables zero-speed counter-rotation (turns only with forward/reverse drive track braking).
  - `step_rcws(...)`: respects `def.rcws_stabilized` (manual roof MGs do not inherit main-gun stabilization) and cleanly no-ops when `rcws_yaw_bone.is_none()`.
  - `compute_ballistic_elevation_rad(distance_m: f32, muzzle_vel_mps: f32, gravity_mps2: f32) -> f32` for LRF FCS auto-zeroing (`0.5 * asin(clamp(g * d / v^2, -0.5, 0.5))`, clamped `[0.0, 0.25 rad]`).

- [ ] **Step 1: Write failing unit tests** in `war_thunder_ballistics.rs` and `abrams_physics.rs`:
  - `three_crew_autoloader_has_no_loader_reload_penalty_and_ready_rack_drains_first`
  - `aphe_detonates_spherically_inside_compartment_and_sets_xray_burst_point`
  - `heavy_he_on_thin_roof_triggers_overpressure_crew_knockout`
  - `cannon_barrel_destruction_sets_ruptured_flag_and_era_hit_sets_depleted_mask`
  - `diesel_engine_responds_without_turbine_lag_and_non_neutral_steer_blocks_pivot_in_place`
  - `unstabilized_rcws_does_not_compensate_hull_yaw_and_lrf_elevation_matches_drop`
- [ ] **Step 2: Run `cargo test -p sector0_ballistics -p sector0_vehicle_physics`** — verify FAIL.
- [ ] **Step 3: Implement `damage.rs`, `xray.rs`, `chassis.rs`, `turret.rs`.**
- [ ] **Step 4: Run `cargo test -p sector0_ballistics -p sector0_vehicle_physics`** — verify PASS.
- [ ] **Step 5: Commit Task 3.**

---

### Task 4: Server Integration — Multi-Vehicle Catalog, Honest Ammo Switch, MG Belts, Dynamic Deck/Barrel Collision, LRF FCS Zeroing & ESS Smoke (`sector0_server`)

**Files:**
- Modify: `crates/sector0_server/src/vehicle_plugin.rs`
- Modify: `crates/sector0_server/src/ballistics_plugin.rs`
- Modify: `crates/sector0_server/src/commands.rs`
- Modify: `crates/sector0_server/tests/proving_ground_e2e.rs`

**Interfaces:**
- Produces in `sector0_server`:
  - **P0-1 / P0-2 / P0-6:** `VehicleCatalog::load_default()` scans `assets/vehicles/*/` (validated via `validate_vehicle_against_geo`, Abrams fallback embedded); `/s0 spawn [id]` & `/s0 target [id]` accept any loaded vehicle ID; `/s0 ammo <slot|kind>` resolves dynamically from `weapon.ammo_ids`; cannon recoil impulse computed from `(shell.mass_kg * shell.muzzle_velocity_mps * 1.45 / 1000.0).clamp(12.0, 48.0)`.
  - **Review 1.3 / 1.4:** `main_barrel_world_segment_at` starts at barrel bone pivot (no `muzzle + 60` gap on long barrels); walking deck heights derived dynamically from `spec.mobility.hull_half_extents_u` (proportionally scaled front glacis / mid deck / engine deck so low-hull tanks never float players).
  - **Honest Ammo Reload (`2.2`):** `Vehicle` tracks `loaded_ammo_slot` separately from `selected_ammo_slot` (`queued`). Switching slots queues the next round without mutating the chambered shell; firing discharges `loaded_ammo_slot`, then reloads `selected_ammo_slot` (skipping empty slots automatically).
  - **Per-Slot Shell Counts + MG Belts (`2.6`):** `Vehicle` tracks `per_slot_ammo: Vec<u16>`, `mg_mag_ammo: Vec<u16>`, `mg_reserve_ammo: Vec<u16>`, `mg_reload_remaining_s: Vec<f32>`. Firing MG decrements belt; hitting `0` starts `mag_reload_s` belt reload if reserve `> 0`.
  - **LRF Auto-Zeroing (`3C`):** `LrfPing` sets `v.lrf_distance_m` AND `v.lrf_zero_m` (when `Optics` is intact) and emits `CrewVoice(RangeMeasured)`. `step_turret` applies `compute_ballistic_elevation_rad(lrf_zero_m, loaded_shell.muzzle_velocity_mps, 9.81)` to elevate the gun automatically for the ranged distance; re-zeroes on shell swap and clears on sky miss (`None`).
  - **Barrel Block Contact Cue (`2.5`):** when `resolve_barrel_block_collision` arrests turret motion while desired slew speed `>= 0.15 rad/s` (throttled to `350 ms`), broadcasts `VehicleCue(BarrelBlockThud, muzzle_world, intensity)`.
  - **ESS (`3B.7`):** toggling `ess_on` on a vehicle with `has_ess == true` sets `FLAG_ESS_ACTIVE` and periodically spawns white exhaust smoke clouds (`blocks_thermal = false`, distinct from grenade `SmokeCloud` `blocks_thermal = true`) at `exhaust` anchors while moving/idling (capped max clouds).
  - **Commander Hunter-Killer (`3C.12`):** when `hunter_killer_active` is true, main turret holds its stabilized world azimuth instead of following camera free-look; when `commander_slew_requested` triggers, main turret slews onto `commander_aim_world`.

- [ ] **Step 1: Write failing E2E tests** in `crates/sector0_server/tests/proving_ground_e2e.rs`:
  - `honest_ammo_switch_fires_chambered_shell_then_loads_queued_and_decrements_per_slot_counts`
  - `mg_belt_depletes_triggers_timed_reload_and_resumes_from_reserve`
  - `lrf_ping_auto_zeroes_cannon_elevation_and_ess_spawns_non_thermal_smoke`
  - `hunter_killer_holds_main_turret_until_commander_slew_command`
- [ ] **Step 2: Run `cargo test -p sector0_server --test proving_ground_e2e`** — verify FAIL.
- [ ] **Step 3: Implement server updates in `vehicle_plugin.rs`, `ballistics_plugin.rs`, `commands.rs`.**
- [ ] **Step 4: Run `cargo fmt --all; cargo test --workspace; cargo clippy --workspace --all-targets -- -D warnings`** — verify PASS.
- [ ] **Step 5: Commit Task 4.**

---

## Milestone M2B — Barrel/Optics Damage, War Thunder Barrel Rupture, Field Repair & Impact Decals

### Task 5: Damaged/Ruptured Barrel Firing Behavior, Field Repair (`R`), & Armor Hit Decals (`sector0_server`)

**Files:**
- Modify: `crates/sector0_server/src/vehicle_plugin.rs`
- Modify: `crates/sector0_server/src/ballistics_plugin.rs`
- Modify: `crates/sector0_server/tests/proving_ground_e2e.rs`

**Interfaces:**
- **Damaged/Ruptured Cannon Barrel (`2.3`):**
  - `barrel_hp_ratio in (0.0..0.5)`: adds deterministic angular scatter (`±1.8°`) and emits `CrewVoice(BarrelDamaged)` when first damaged.
  - `barrel_hp_ratio == 0.0` (`FLAG_BARREL_RUPTURED`): firing attempts misfire/banana-peel rupture — shell spawns at `0.15×` velocity with `±12°` scatter, deals `45` self-damage to `Breech`, plays rupture cue, and does NOT pierce heavy armor cleanly until repaired.
- **Field Repair (`2.4`):**
  - When `repair_requested` is pressed (or held) while `!knocked_out`, horizontal speed `< 0.5 m/s`, and any module/track/barrel/optics has `hp < max_hp`: server sets `FLAG_REPAIRING`, locks throttle/steer/firing, computes duration `(10.0 + broken_count * 4.0).clamp(10.0, 26.0) s`, emits `CrewVoice(RepairStarted)`, advances `repair_progress` each tick, and on `1.0` restores destroyed tracks/barrel/breech/engine/optics to `65%` operational HP (`destroyed = false`, clears `FLAG_BARREL_RUPTURED` / `FLAG_OPTICS_DAMAGED`), emitting `CrewVoice(RepairDone)`. Moving or getting knocked out cancels repair cleanly.
- **Persistent 3D Hit Decals (`3B.9`) & Event Cues (`3A.1 / 3A.5 / 3B.8`):**
  - On every armor impact (`Penetration`, `Ricochet`, `NonPenetration`) against a vehicle: transform world entry point & normal into the struck `armor_plate.parent_bone` local space and broadcast `VehicleHitDecalMsg`.
  - Broadcast `VehicleCue(EraDetonate)` on ERA consumption, `VehicleCue(TrackSnap)` when left/right track transitions to broken, `VehicleCue(ConcussionNonPen)` to seated crew when `caliber_mm >= 40.0` non-pens/ricochets off their tank, and periodic `VehicleCue(CookoffPop)` every `2.5–5.0 s` on burning knocked-out wrecks (`fuel_fire_active && knocked_out`).
  - Broadcast `CrewVoice` cues on shooter/victim transitions (`Penetration`, `Ricochet`, `NonPen`, `TargetDestroyed`, `Loaded`, `TrackBroken`, `FireAlert`).

- [ ] **Step 1: Write failing E2E tests** in `proving_ground_e2e.rs`:
  - `ruptured_barrel_misfires_until_field_repair_restores_barrel_and_tracks`
  - `moving_cancels_field_repair_and_armor_hits_broadcast_bone_local_hit_decals_and_cues`
- [ ] **Step 2: Run `cargo test -p sector0_server --test proving_ground_e2e`** — verify FAIL.
- [ ] **Step 3: Implement Task 5 in `vehicle_plugin.rs` and `ballistics_plugin.rs`.**
- [ ] **Step 4: Run `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings`** — verify PASS.
- [ ] **Step 5: Commit Task 5.**

---

## Milestone M2C — Client 3D Visuals, VFX, Reticles, FLIR Generations, Barrel Rupture, ERA Detach & Hunter-Killer

### Task 6: Client Keybinds, Input Controller, Dynamic Deck/Barrel Collision & Hunter-Killer Camera (`client/input`)

**Files:**
- Modify: `client/src/main/java/com/sector0/client/input/Sector0Keybinds.java`
- Modify: `client/src/main/java/com/sector0/client/input/VehicleInputController.java`
- Modify: `client/src/main/java/com/sector0/client/input/VehicleCollisionHelper.java`
- Modify: `client/src/main/java/com/sector0/client/state/ClientWorldState.java`
- Modify: `client/src/main/java/com/sector0/client/state/VehicleClientEntity.java`
- Modify: `client/src/main/java/com/sector0/client/qa/QaControlState.java`
- Modify: `client/src/main/java/com/sector0/client/qa/QaBridgeServer.java`
- Test: `client/src/test/java/com/sector0/client/input/VehicleInputAndOpticsTest.java`
- Test: `client/src/test/java/com/sector0/client/input/VehicleCollisionAndShakeTest.java`

**Interfaces:**
- Keybinds: `1/2/3/4` dynamic ammo slots (`new boolean[4]`), `R` field repair toggle, `H` ESS exhaust smoke toggle, `C` Commander Hunter-Killer mode toggle (with `LMB`/`V` triggering `commanderSlewRequested`), `U` active IR spotlight toggle.
- `VehicleCollisionHelper`: derive barrel start from barrel bone pivot (fixes long L/55A1 barrel gap) and derive stepped hull deck heights from `spec.mobility().hullHalfExtentsU()` (matches server Task 4!).
- `VehicleClientEntity`: stores ring buffer (max 24) of `VehicleHitDecal`s (with timestamp for glowing-orange-to-black cooling curve), `opticSmokeVeilSec`, `opticRecoilKickRad`, `barrelThudShake`, and `concussionAlpha`.

- [ ] **Step 1: Add JUnit tests** in `VehicleInputAndOpticsTest.java` & `VehicleCollisionAndShakeTest.java` covering 4th ammo slot selection, `R`/`H`/`C`/`U` state transitions, long-barrel continuous OBB, and low-hull dynamic deck heights.
- [ ] **Step 2: Run `.\gradlew.bat test`** — verify FAIL.
- [ ] **Step 3: Implement input, keybinds, collision helper, world state, and QA bridge hooks.**
- [ ] **Step 4: Run `.\gradlew.bat test`** — verify PASS.
- [ ] **Step 5: Commit Task 6.**

---

### Task 7: Client 3D Rendering & VFX — Ruptured Barrel "Banana Peel", Visual ERA Detachment, Cooling 3D Armor Holes, Exhaust/Muzzle Dust/ESS/Cookoff VFX & APHE X-Ray (`client/render`, `client/vfx`)

**Files:**
- Modify: `client/src/main/java/com/sector0/client/render/Sector0WorldRenderer.java`
- Modify: `client/src/main/java/com/sector0/client/render/VehicleHologramRenderer.java`
- Modify: `client/src/main/java/com/sector0/client/vfx/Sector0ParticleEmitter.java`
- Modify: `client/src/main/java/com/sector0/client/vfx/OpticPostEffectController.java`
- Modify: `client/src/main/resources/assets/sector0/post_effect/flir.json` (and shader uniform if needed for `flir_gen`)
- Test: `client/src/test/java/com/sector0/client/vfx/VfxPoolsTest.java`
- Test: `client/src/test/java/com/sector0/client/hud/VehicleHologramAndHudTest.java`

**Interfaces:**
- **War Thunder Barrel Rupture (`2.3`):** when `FLAG_BARREL_RUPTURED` is set, `Sector0WorldRenderer` splits/hides the forward barrel tip section and renders 4 splayed, jagged, charred steel "banana-peel" petals flared outward around the split muzzle in voxel style!
- **Visual ERA Detachment (`3A.1`):** maps each ERA plate in `spec.armorPlates()` to its geo group/bone (via `parent_bone` / plate bounds); when bit `i` in `eraDepletedMask` is set, hides the corresponding ERA brick cubes on the 3D tank and spawns orange flash + flying pixel bricks + white smoke on `EraDetonate` cue.
- **Cooling 3D Armor Penetration Holes & Ricochet Gouges (`3B.9`):** renders bone-attached 3D quads/pixel craters on the tank's live bone matrices — glowing incandescent orange (`0..4 s`), cooling to dark red (`4..10 s`), then charred black soot crater (or bright silver-steel gouge streak for ricochets)!
- **Muzzle Ground Shockwave Dust + Bore Smoke + Diesel Soot vs Turbine FLIR Plume + Wreck Cookoff Pops (`3A.2 / 3A.4 / 3B.8`):**
  - Main cannon shot emits an expanding ground dust ring directly below muzzle (tinted to block underneath), 2.5 s bore-evacuator smoke wisps from barrel tip, and optic smoke veil (`0.75 s`) + vertical recoil kick when in 1st-person optics (`3B.10`).
  - `EngineKind.DIESEL` emits dark soot puffs on throttle spikes; `EngineKind.TURBINE` emits subtle light haze with bright FLIR thermal signature.
  - `CookoffPop` cue spawns sudden spark fountains + glowing ember cubes shooting out of turret hatches on burning wrecks.
  - `BarrelBlockThud` cue spawns stone/brick dust & steel sparks right at the muzzle tip.
- **P0-4 / P0-5 / APHE X-Ray (`3B.6`):** `resolveBlowoutOrigin` reads the vehicle's actual `blowoutPanel == true` module bone & center; tracer colors use `ShellKind`; X-Ray renders `apheBurstPoint` as an expanding fiery pixel sphere with 360° spall rays and displays `OVERPRESSURE` banner on HE overpressure kills.
- **FLIR Generations (`3C.11`):** `OpticPostEffectController` scales FLIR grain/resolution/contrast by `optic.flirGen()` (`3` = crisp Abrams/T-90M/Leopard, `2` = medium T-72B3, `1` = coarse, `0` = NVG-only T-55AM); active IR spotlight (`FLAG_IR_SPOTLIGHT`) brightens NVG and draws a bright glare flare in enemy NVG.

- [ ] **Step 1: Add JUnit tests** for blowout origin resolution, `ShellKind` tracer/HUD mapping, ERA mask parsing, decal cooling color curve, and `flirGen` parameters.
- [ ] **Step 2: Run `.\gradlew.bat test`** — verify FAIL.
- [ ] **Step 3: Implement renderer, hologram, VFX emitter, and optic post-effect updates.**
- [ ] **Step 4: Run `.\gradlew.bat test`** — verify PASS.
- [ ] **Step 5: Commit Task 7.**

---

### Task 8: Nation-Authentic Reticles, Dynamic 1–4 Slot Weapon Bar, MG Ammo & LRF/Repair/Hunter-Killer HUD (`client/hud`)

**Files:**
- Modify: `client/src/main/java/com/sector0/client/hud/Sector0HudRenderer.java`
- Test: `client/src/test/java/com/sector0/client/hud/VehicleHologramAndHudTest.java`

**Interfaces:**
- **Dynamic 1–N Ammo Slots + Per-Type Counts + `[NEXT]` Queue (`1.1 / 2.2 / 2.6`):** renders `weapon.ammoIds().size()` slots (3 on Abrams, 4 on T-55AM), showing each slot's own remaining shell count (`perSlotAmmo`), green border on `loadedAmmoSlot` (in breech), amber `[NEXT]` badge on `selectedAmmoSlot` when queued differently, plus compact Coax & RCWS belt counters (`200/2000` + thin belt-reload progress bar).
- **Nation-Authentic Optics Reticles (`3A.3`):** switches reticle geometry & tint by `optic.reticleStyle()` (`NATO_ABRAMS`, `NATO_LEOPARD`, `RU_SOSNA`, `RU_TSHSM`).
- **Clear LRF FCS Readout & Status Chips (`3C`):**
  - Always show compact keybind chips: `T STAB`, `L LGT`, `V LRF` (shows live `V LRF 42m [FCS]` in both 3rd-person and 1st-person!), `H ESS` (when `hasEss`), `C CITV` (when commander sight exists), `R REP` (with live repair progress bar when repairing or damaged modules hint!).
  - When `FLAG_OPTICS_DAMAGED` is set, show subtle `"OPTICS DMG — NO LRF"` warning + intermittent FLIR static flicker.
  - When `FLAG_HUNTER_KILLER` is active, show `"CITV HUNTER-KILLER [LMB: SLEW GUN]"` top pill and independent commander crosshair.

- [ ] **Step 1: Add JUnit HUD layout & non-overlap tests** in `VehicleHologramAndHudTest.java` verifying 3-slot & 4-slot bars, `[NEXT]` badge logic, MG counter formatting, and LRF FCS header string.
- [ ] **Step 2: Run `.\gradlew.bat test`** — verify FAIL.
- [ ] **Step 3: Implement `Sector0HudRenderer.java` updates.**
- [ ] **Step 4: Run `.\gradlew.bat test`** — verify PASS.
- [ ] **Step 5: Commit Task 8.**

---

## Milestone M2D — ElevenLabs Mechanical SFX, Russian Crew Voices (American Accent for USA), & Full Abrams Live GPU QA

### Task 9: ElevenLabs Mechanical SFX & Accented Russian Crew Voiceover Engine (`client/audio`)

**Files:**
- Create: `client/src/main/resources/assets/sector0/sounds/abrams/barrel_thud.ogg`
- Create: `client/src/main/resources/assets/sector0/sounds/abrams/track_snap.ogg`
- Create: `client/src/main/resources/assets/sector0/sounds/abrams/field_repair.ogg`
- Create: `client/src/main/resources/assets/sector0/sounds/abrams/concussion_ring.ogg`
- Create: `client/src/main/resources/assets/sector0/sounds/abrams/cookoff_pop.ogg`
- Create: `client/src/main/resources/assets/sector0/sounds/abrams/era_detonate.ogg`
- Create: `client/src/main/resources/assets/sector0/sounds/abrams/reload_autoloader.ogg`
- Create: `client/src/main/resources/assets/sector0/sounds/diesel/diesel_idle.ogg`
- Create: `client/src/main/resources/assets/sector0/sounds/diesel/diesel_high.ogg`
- Create: `client/src/main/resources/assets/sector0/sounds/crew/usa/*.ogg` (9 crisp Russian tactical radio callouts spoken with authentic American accent via ElevenLabs TTS + radio bandpass EQ via `ffmpeg`: `penetration`, `ricochet`, `non_pen`, `target_destroyed`, `loaded`, `track_broken`, `fire_alert`, `barrel_damaged`, `range_measured`)
- Modify: `client/src/main/resources/assets/sector0/sounds.json`
- Modify: `client/src/main/java/com/sector0/client/audio/Sector0AudioEngine.java`
- Test: `client/src/test/java/com/sector0/client/audio/Sector0AudioEngineTest.java`

**Interfaces:**
- `Sector0AudioEngine` selects engine loop pair by `spec.mobility().engineKind()` (`TURBINE` vs `DIESEL` — completes `P0-7`!), selects reload lock sound by loader presence (`RELOAD_LOCK` manual vs `RELOAD_AUTOLOADER`), plays spatial `VehicleCue` SFX (`BARREL_THUD`, `TRACK_SNAP`, `ERA_DETONATE`, `COOKOFF_POP`, `CONCUSSION_RING`, looping `FIELD_REPAIR`), and routes `CrewVoice(kind)` through a nation-indexed voice bank (`crew.<nation>.<event>`) with strict 1.8 s anti-spam cooldown & priority preemption (e.g. `TargetDestroyed` / `FireAlert` preempts `Loaded`).

- [ ] **Step 1: Generate mechanical SFX (`eleven_text_to_sound_v3`) and USA-accented Russian crew voice lines (ElevenLabs TTS + voice design/selection for authentic American-accented Russian speaker) and audition every file with `read_file`, then convert to 44.1 kHz mono Vorbis `.ogg` (radio bandpass 320–3400 Hz + mild compression on crew voices; seamless crossfade on loops).**
- [ ] **Step 2: Register all new sound events in `sounds.json` and write failing tests** in `Sector0AudioEngineTest.java` (diesel vs turbine loop selection, crew voice cooldown & priority preemption, repair loop activation).
- [ ] **Step 3: Implement `Sector0AudioEngine.java` sound routing and crew voice controller.**
- [ ] **Step 4: Run `.\gradlew.bat test jar --rerun-tasks --no-daemon`** — verify PASS.
- [ ] **Step 5: Commit Task 9.**

---

### Task 10: End-to-End Abrams Live GPU MCP QA & Regression Sign-Off (`sector0-qa`)

**Files:**
- Verify full repo: `cargo fmt --all`, `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo build --bin sector0_server`, `.\gradlew.bat test jar --rerun-tasks --no-daemon`.
- Live GPU MCP QA (`sector0-qa`, `1280×720`, 60 FPS):
  1. **LRF FCS Zeroing (`V`)**: aim at Target Abrams 40 m away, press `V` → verify HUD displays `LRF ~40m [FCS]`, `lrfZeroM` active, cannon auto-elevates cleanly, screenshot verified.
  2. **Honest Reload + Per-Slot Shells + MG Belts**: switch ammo `1 → 2` → verify `[NEXT]` badge & chambered shell fires first before slot 2 loads; fire Coax MG → verify `mgMagAmmo` decrements and HUD displays belt count.
  3. **ERA Detachment + 3D Armor Penetration Hole + HE Overpressure**: shoot Target Abrams ERA skirt with HEAT → verify `eraDepletedMask != 0`, visual ERA brick vanishes, glowing 3D hit decal appears on target hull; shoot thin roof/breech/barrel → verify ruptured banana-peel barrel visual & `/s0 repair` or `R` field repair restoring broken track/barrel!
  4. **ESS Exhaust Smoke (`H`) & Commander Hunter-Killer (`C`)**: activate `H` → verify white exhaust smoke trail (transparent in FLIR!); enter `C` Hunter-Killer → rotate camera 90° without moving main turret, pulse slew → verify main turret slews onto commander aim!
  5. **Audio & Perf Sign-Off**: inspect `client.log` for zero missing `.ogg` / OpenAL warnings, `overlaps: []`, `fps >= 55`, zero clipping.

- [ ] **Step 1: Run full Rust + Java automated suites.**
- [ ] **Step 2: Execute live GPU MCP QA scenarios and visually inspect every screenshot via `read_file`.**
- [ ] **Step 3: Fix any polish issues found during QA, re-verify, and update live server on `0.0.0.0:25565`.**
- [ ] **Step 4: Push branch / open PR for review — ready to plug in T-90M, Leopard 2A7V, T-72B3, and T-55AM next!**
