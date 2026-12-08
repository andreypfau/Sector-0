# UAV Overhaul v2 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Fix all 13 playtest issues across Sector-0's UAV flight feel, lifecycle/chunk loading, impact detonation, RQ-20/launcher workflows, 3D held hands & Mavic rear battery, Mavic OcuSync feed/HUD, client/server stutter, and explosion shake + mild concussion onset.

**Architecture:** Server remains authoritative for UAV state, combat, detonation, and `ColumnLoading` chunk tickets, while client runs 128 Hz render-frame flight prediction with Betaflight `bfRate` + 40 ms angular inertia LPF reconciled smoothly against tick-anchored `UavStateBatchMsg` snapshots. All standalone drones/launchers follow the Creative Inventory Contract (`AGENTS.md`).

**Tech Stack:** Rust (`bevy_ecs`, `mcrs` engine, `glam`), Java 25 Fabric Loom client (Minecraft `26.4-snapshot-7`, JUnit 5, GLSL post-shaders, Bedrock `.geo.json`).

**Spec:** `docs/superpowers/specs/2026-12-08-uav-overhaul-v2-design.md`

## Global Constraints

- Work exclusively inside worktree `F:\mine_wars\Sector-0\.worktrees\feat-uav-overhaul-v2` on branch `feat/uav-overhaul-v2`.
- Rust toolchain: `$env:PATH = "C:\Users\cosag\.cargo\bin;" + $env:PATH`; verify with `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
- Java toolchain: `$env:JAVA_HOME = "C:\Program Files\Eclipse Adoptium\jdk-25.0.3.9-hotspot"`; verify with `.\gradlew.bat test jar --no-daemon` inside `client/`.
- Every `sector0_protocol` wire change MUST match `Sector0Protocol.java` byte-for-byte with codec tests on both Rust and Java.
- Every new non-vehicle item (`shahed_136`, `lancet_3`) MUST satisfy `AGENTS.md` Creative Inventory Contract (assets, 32×32 icon, EN/RU UTF-8 no-BOM lang, `EquipmentAssetRegistry.CREATIVE_EQUIPMENT_ITEM_IDS`, `CreativeInventoryParityTest`).
- Never overwrite or break `25c5b76` medical UI changes. Keep `UavWorkbenchScreen` / `EquipmentWorldRenderer` medical hooks intact.

## Review Focus

- **Wire desync on `UavStateBatchMsg` / `UavFlightPhase::GroundedIdle`:** Rust and Java decoders must agree on `server_tick: u32` header and phase `11`, or every client disconnects/misreads batches (tested in Task 1 Rust + Java codec roundtrip tests).
- **Leaked `ColumnLoading` chunk tickets:** Despawning, detonating, recovering, or moving a UAV across chunk borders must never orphan a ticket or double-decrement a column count (tested in Task 2 unit test covering spawn → move → despawn/recover).
- **Launcher pack-up & empty reload regression:** Existing tests expecting armed launchers or pack-up guards must align with empty-by-default placement + inventory `shahed_136`/`lancet_3` loading (tested in Task 2).
- **FPV stuck grounded or crashing on disconnect:** Placing a quad in `GroundedIdle`, connecting, taking off, disconnecting in midair, and reconnecting must keep the drone alive and controllable without sudden crash or rubber-band (tested in Tasks 2 & 4).
- **Zero-concussion vs stacked-concussion audio gating:** Mild onset tinnitus (`0.85..2.8 kPa`) must fire cleanly on first transition from `0`, must not loop infinitely, and must still escalate cleanly into heavy concussion at `>= 2.8 kPa` (tested in Task 8).

---

### Task 1: Protocol Wire Extensions + Betaflight Quad Kinematics + Steep Terminal Dive + Mild Concussion Math

**Files:**
- Modify: `crates/sector0_protocol/src/messages.rs`
- Modify: `crates/sector0_protocol/src/codec.rs`
- Modify: `crates/sector0_ballistics/src/quad_flight.rs`
- Modify: `crates/sector0_ballistics/src/uav_flight.rs`
- Modify: `crates/sector0_ballistics/src/blast_physics.rs`
- Modify: `client/src/main/java/com/sector0/client/net/Sector0Protocol.java`
- Modify: `client/src/main/java/com/sector0/client/state/ClientWorldState.java` (receive `serverTick` on `UavStateBatch` & handle `PHASE_GROUNDED_IDLE = 11`)
- Test: `crates/sector0_protocol/src/codec.rs`, `crates/sector0_ballistics/src/quad_flight.rs`, `crates/sector0_ballistics/src/uav_flight.rs`, `crates/sector0_ballistics/src/blast_physics.rs`, `client/src/test/java/com/sector0/client/net/Sector0ProtocolTest.java`

**Interfaces:**
- Produces (Rust):
  - `UavFlightPhase::GroundedIdle = 11` (`TryFrom<u8>` accepts `0..=11`)
  - `UavStateBatchMsg { pub server_tick: u32, pub entries: Vec<UavStateEntry> }`
  - `UavEquipmentActionMsg`: document `action = 6` (`PlaceQuadGround`)
  - `UavCommandMsg`: document `action = 3` (`ReturnToHome`)
  - `FpvControlInputMsg`: document `flags bit 2` (`motors_armed`)
  - `sector0_ballistics::quad_flight::bf_rate(input: f32, rc_rate: f32, super_rate: f32, expo: f32) -> f32`
  - `QuadUavState` fields: `grounded_idle: bool`, `detached_hover: bool`, `smooth_yaw_rate: f32`, `smooth_pitch_rate: f32`, `smooth_roll_rate: f32`; constructor `QuadUavState::from_spec_grounded(...)`
  - `sector0_ballistics::blast_physics::{CONCUSSION_MILD_ONSET_MIN_KPA, concussion_mild_onset_01}` (`0.85..2.8 kPa -> 0.0..=1.0`)
- Produces (Java):
  - `Sector0Protocol.UavStateBatch(int serverTick, List<UavStateEntry> entries)`
  - `Sector0Protocol.UAV_PHASE_GROUNDED_IDLE = 11`, `UAV_ACTION_PLACE_QUAD_GROUND = 6`, `UAV_CMD_RTH = 3`, `FPV_FLAG_MOTORS_ARMED = 0x04`

- [ ] **Step 1: Write failing Rust & Java tests**
  - `crates/sector0_protocol/src/codec.rs`: roundtrip `UavStateBatchMsg` with `server_tick = 4242` and `flight_phase = UavFlightPhase::GroundedIdle`.
  - `crates/sector0_ballistics/src/quad_flight.rs`:
    1. `bf_rate_matches_betaflight_curve`: `bf_rate(0.0, 1.15, 0.67, 0.0) == 0.0`, `bf_rate(1.0, 1.15, 0.67, 0.0)` within `696.0..698.0 deg/s`, `bf_rate(0.25, 1.15, 0.67, 0.0)` within `68.5..69.6 deg/s`.
    2. `acro_angular_lpf_smooths_step_input`: stepping 1 tick (`0.05s`) with full roll step does not reach >65% of target rate on frame 1 (40 ms LPF `dt/(dt+0.04)`).
    3. `stabilized_and_hover_respect_max_tilt_without_snap`: stepping 1 tick (`0.05s`) with `pitch = 1.0` keeps `|pitch_rad| <= spec.stabilized_max_tilt_deg.to_radians()` and increases smoothly rather than jumping to `1.35 rad`.
    4. `grounded_idle_stays_parked_and_lifts_off_on_arm_throttle`: `from_spec_grounded` has `rotor_rpm == 0`, zero battery drain while grounded, transitions to flight when `motors_armed && throttle > 0.15`.
    5. `detached_hover_holds_altitude_for_fpv`: setting `detached_hover = true` on an airborne FPV quad keeps `|vel.y| < 1.5` and `pos.y` within `2 m` over 3 s instead of ballistic crash.
  - `crates/sector0_ballistics/src/uav_flight.rs`:
    1. `terminal_dive_descends_immediately_without_outward_standoff_loop`: Shahed-136 at 120 m orbit (100 m AGL) and Lancet-3 at 95 m orbit (80 m AGL) commanded `command_dive_now` lose `>= 15 m` altitude within `2.5 s` and reduce horizontal distance to target (no outward breakaway to `145 m+`).
    2. `rq20_climb_steers_toward_orbit_and_enters_loiter_quickly`: RQ-20 hand-launched toward target 120 m away at `75 m` target alt enters `LoiterOrbit` within `16 s` instead of flying 580 m straight past target.
  - `crates/sector0_ballistics/src/blast_physics.rs`: `concussion_mild_onset_01(0.84) == 0.0`, `concussion_mild_onset_01(1.825)` in `0.45..0.55`, `concussion_mild_onset_01(2.8) == 1.0`.
  - `Sector0ProtocolTest.java`: decode/encode `UavStateBatch` with `serverTick` and `UAV_PHASE_GROUNDED_IDLE`.

- [ ] **Step 2: Run targeted tests to verify they fail**
  - Run `cargo test -p sector0_protocol -p sector0_ballistics` (expected FAIL).

- [ ] **Step 3: Implement protocol, quad_flight, uav_flight, blast_physics, and Java wire mirror**
  - In `crates/sector0_protocol/src/messages.rs` & `codec.rs`: add `UavFlightPhase::GroundedIdle = 11`, `server_tick: u32` on `UavStateBatchMsg`, update wire codec + all Rust callers constructing `UavStateBatchMsg` (pass `sim_tick` in `uav_plugin.rs`).
  - In `crates/sector0_ballistics/src/quad_flight.rs`:
    - Implement `pub fn bf_rate(input: f32, rc_rate: f32, super_rate: f32, expo: f32) -> f32` matching `FPVtoMinecraft` verbatim.
    - Add `smooth_yaw_rate`, `smooth_pitch_rate`, `smooth_roll_rate`, `grounded_idle`, `detached_hover` to `QuadUavState`.
    - In `Acro`: compute target rates via `bf_rate(..., 1.15, 0.67, 0.0)`, apply 40 ms LPF (`alpha = dt / (dt + 0.04)`), scale by `(1.05 / mass_kg.max(0.25)).sqrt()`, rotate orthonormal 3D basis (`Quat`) to avoid Euler gimbal lock.
    - In `Stabilized` / `HoverRecon`: cap target tilt to `stabilized_max_tilt_deg.to_radians()` (default `50°` FPV, `28°` Mavic), apply smooth attitude slew (`tau = 0.07s` FPV, `0.14s` Mavic) and yaw rate inertia (`tau = 0.08s`).
    - In `GroundedIdle`: hold position on ground (`vel = 0`, `rotor_rpm = 0`, no battery drain), gently level attitude, wake on `motors_armed && throttle > 0.10`.
    - In `detached_hover` (when `operator_detached_hover && battery > 0 && !link_lost`): run gentle hover-hold PD controller (`v_des = 0`) even for FPV (`!supports_hover_hold`) so operator can exit and reconnect without losing the drone.
  - In `crates/sector0_ballistics/src/uav_flight.rs`:
    - Replace the `min_standoff = (r_turn * 2.15).max(145.0)` flat breakaway logic in `step_dive_pn_kinematics`: allow banked descending turn toward target immediately; start pitching down as soon as `cos_horiz >= 0.25` (full steep dive once `cos_horiz >= 0.60`, and only perform a single tight banked descending turn when `cos_horiz < 0.25` — NEVER flying flat outward away from target!).
    - In `HandLaunchClimb` / `Climb`: steer horizontally toward first waypoint / `target_pos` while climbing, and allow transition to `LoiterOrbit` as soon as `d_horiz <= orbit_radius * 1.35` (continuing climb gently inside the orbit up to `target_alt`).
  - In `crates/sector0_ballistics/src/blast_physics.rs`: add `CONCUSSION_MILD_ONSET_MIN_KPA = 0.85` and `concussion_mild_onset_01(kpa)`.
  - Mirror `serverTick` + `UAV_PHASE_GROUNDED_IDLE` in `Sector0Protocol.java` and update `ClientWorldState.java` call site.

- [ ] **Step 4: Run full Rust + Java tests & lint**
  - Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test -p sector0_protocol -p sector0_ballistics -p sector0_server --quiet`, and `.\gradlew.bat test --no-daemon` in `client/`. Expected: PASS.

- [ ] **Step 5: Commit**
  - `git commit -m "feat(uav): add tick-anchored batches, Betaflight LPF kinematics, steep dive, and mild concussion math"`

---

### Task 2: Server Standalone `shahed_136`/`lancet_3` Items, Empty Launchers, Ground Quad Placement, Disconnect Hover & `ColumnLoading` Chunk Tickets

**Files:**
- Modify: `crates/sector0_server/src/equipment_items.rs`
- Modify: `crates/sector0_server/src/uav_plugin.rs`
- Modify: `assets/uav/fpv_quad_10/fpv_quad_10.uav.json` (ensure `arming_min_dist_m = 2.5`)
- Modify: `assets/uav/rq20_puma/rq20_puma.uav.json` (ensure practical `cruise_alt_default_m = 75.0`, `loiter_orbit_radius_m = 90.0`)
- Test: `crates/sector0_server/src/equipment_items.rs`, `crates/sector0_server/tests/uav_lifecycle_tests.rs` (or existing UAV integration tests in `crates/sector0_server/tests/`)

**Interfaces:**
- Consumes: `UavFlightPhase::GroundedIdle`, `QuadUavState::from_spec_grounded`, `detached_hover`, `UAV_ACTION_PLACE_QUAD_GROUND = 6`, `mcrs_minecraft_engine_world::world::lifecycle::column_loading::ColumnLoading`
- Produces:
  - `equipment_items::{ITEM_ID_SHAHED_136, ITEM_ID_LANCET_3}` (`ALL_EQUIPMENT_ITEM_IDS.len() == 21`)
  - Empty launcher placement (`LAUNCHER_STATE_EMPTY = 3`) + inventory-driven `LAUNCHER_INTERACT_RELOAD_DRONE = 2` consuming `shahed_136` / `lancet_3` + pack-up returning launcher (and drone if loaded)
  - `UAV_ACTION_PLACE_QUAD_GROUND = 6` placing FPV/Mavic on ground in `GroundedIdle` without camera lock
  - Ref-counted `UavChunkTicketTracker` driving `ColumnLoading::add_ticket` / `remove_ticket` for every active UAV

- [ ] **Step 1: Write failing tests**
  - `equipment_items.rs`: `all_21_equipment_ids_resolve_distinct_metadata_and_head_slot_goggles` verifying `ITEM_ID_SHAHED_136` and `ITEM_ID_LANCET_3` (`max_stack == 1`, `item.sector0.<id>`, `sector0:<id>`).
  - Server UAV lifecycle tests verifying:
    1. Placing `shahed_launcher_rail` / `lancet_3_catapult` via `UAV_ACTION_PLACE_LAUNCHER` spawns in `LAUNCHER_STATE_EMPTY` (`loaded_drone == false, reserve_drones == 0`); reload fails without `shahed_136`/`lancet_3` in inventory and succeeds + consumes item when present; pack-up succeeds when empty (returns launcher) and when armed (returns launcher + drone item).
    2. Placing `fpv_quad_10` via `UAV_ACTION_PLACE_QUAD_GROUND (6)` spawns in `UavFlightPhase::GroundedIdle` with `operator_live == None`; connecting via `EnterFeed`, arming/throttling lifts off, and exiting via `ExitFeed` leaves the airborne FPV quad hovering (`detached_hover == true`, NOT despawning/crashing).
    3. `UavChunkTicketTracker` adds a `ColumnLoading` ticket on spawn, migrates it on chunk boundary crossing (refcount `1` on new, `0` on old), and releases cleanly on despawn/recovery without underflow.

- [ ] **Step 2: Run tests to verify failure**
  - Run `cargo test -p sector0_server --quiet`.

- [ ] **Step 3: Implement server items, empty launchers, ground placement, disconnect persistence & chunk tickets**
  - Add `ITEM_ID_SHAHED_136` (`minecraft:phantom_membrane`, `fallback_kind: 1059`) and `ITEM_ID_LANCET_3` (`minecraft:feather`, `fallback_kind: 1060`) to `equipment_items.rs`. Remove aliasing in `canonical_launcher_id` (`uav_plugin.rs`).
  - Update `UAV_ACTION_PLACE_LAUNCHER`: spawn with `loaded_drone: false, reserve_drones: 0`. Keep `spawn_launcher_for_command(..., preloaded: bool)` so proving ground / `/uav` admin command still works cleanly while player-placed launchers start empty.
  - Update `LAUNCHER_INTERACT_RELOAD_DRONE`: verify player carries matching drone item (`shahed_136` or `lancet_3`), consume 1 from inventory (unless Creative infinite or supply zone), start reload timer (`4.0 s` Lancet, `6.0 s` Shahed — snappy field reload!).
  - Update `LAUNCHER_INTERACT_PACK_UP`: allow packing up both empty and armed launchers; return launcher item (+ drone item if `loaded_drone == true`).
  - Implement `UAV_ACTION_PLACE_QUAD_GROUND = 6`: raycast aimed solid block within `6.0 m` (fallback `1.5 m` in front at player feet), spawn quad in `GroundedIdle` resting at `hit_y + 0.08`, preserve battery/payload/fiber loadout, consume item, keep `operator_live = None`.
  - Update `safe_transition_uav_on_detach`: for intentional `ExitFeed`, if `grounded_idle` keep `GroundedIdle`; if airborne quad (`fpv_quad_10` or `mavic_3t`) with battery > 0, set `detached_hover = true` (stay hovering at current pos instead of `link_lost` crash!). Reserve `link_lost` failsafe crash for actual signal loss / EW jam!
  - Implement `UavChunkTicketTracker` inside `uav_plugin.rs` synced against `Query<&mut ColumnLoading>` on the Overworld `Dimension`: add/migrate/remove tickets automatically for every active UAV in `UavRegistry`. Update any pre-existing tests that asserted pre-loaded player placement.

- [ ] **Step 4: Verify all Rust tests & clippy**
  - Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test -p sector0_server --quiet`. Expected: PASS.

- [ ] **Step 5: Commit**
  - `git commit -m "feat(uav): standalone shahed/lancet items, empty launchers, ground quad placement, disconnect hover, and server chunk tickets"`

---

### Task 3: Server First-Hit Impact Detonation, RQ-20 Mission/Tablet Support & Tick Performance

**Files:**
- Modify: `crates/sector0_server/src/uav_plugin.rs`
- Test: `crates/sector0_server/tests/` (impact detonation + RQ-20 mission + perf cache tests)

**Interfaces:**
- Consumes: `UavLaunchOrderMsg` (`launcher_id == 0` for `rq20_puma`), `UAV_CMD_RTH = 3`, `ITEM_ID_UAV_TABLET`, `ColumnLoading` tickets from Task 2
- Produces:
  - Reliable multi-probe swept voxel & vehicle impact detonation (`>= 2.0 m/s`, `>= 2.5 m` arming)
  - `rq20_puma` mission launch via `UavLaunchOrderMsg(launcher_id = 0)`, live `uav_tablet` camera attach, in-flight `UAV_CMD_RETARGET` & `UAV_CMD_RTH (3)`
  - Hysteresis-gated `StrategicCameraView` (no 20 Hz re-insert, 2-chunk deadband, radius 8), cached 4 Hz RF LOS (0 Hz on fiber), grounded-flag fiber nodes (`64 m` max ray), pre-cached tick `vehicle_bones`

- [ ] **Step 1: Write failing tests**
  1. `fpv_detonates_on_first_hard_impact_with_ground_and_vehicle`: armed FPV (`pg7vl_warhead`) hitting a solid block at `>= 2.5 m` from home & `>= 2.5 m/s` (including grazing/off-center nose hit at `0.30 m` offset) and hitting a vehicle chassis/turret AABB detonates (`warhead_detonated == true`, `ExplosionRequest` queued) on the VERY FIRST impact.
  2. `fpv_self_destruct_and_shootdown_detonate_payload_warhead`: `UAV_CMD_ABORT_SELF_DESTRUCT` on an FPV carrying `pg7vl_warhead` detonates its payload warhead.
  3. `rq20_mission_launch_retarget_rth_and_tablet_feed`: `UavLaunchOrderMsg` with `launcher_id = 0, uav_spec_id = "rq20_puma"` spawns RQ-20 with provided waypoints/orbit/target, allows `EnterFeed` camera attach, accepts `UAV_CMD_RETARGET` and `UAV_CMD_RTH (3)`.
  4. `strategic_camera_view_hysteresis_skips_redundant_inserts`: moving UAV within 1 chunk of current view center does not re-trigger `StrategicCameraView` change.

- [ ] **Step 2: Run tests to verify failure**
  - Run `cargo test -p sector0_server --quiet`.

- [ ] **Step 3: Implement impact sweep, RQ-20 mission/tablet flow & server perf fixes**
  - Impact detonation (`uav_plugin.rs`):
    - Use `impact_detonate_min_speed_mps.max(2.0)` (down from `4.0`).
    - Multi-probe voxel sweep: cast center ray plus 4 offset rays (`±radius` lateral/vertical, `radius = 0.35 m` quad / `0.65 m` fixed-wing) + nose tip point check (`is_block_solid(pos + fwd * radius)`).
    - Vehicle impact sweep: check `first_vehicle_surface_hit` AND swept inflated vehicle hull/turret AABB intersection (`expand(radius)`) so drones hitting tracks/corners/plate seams detonate 100% reliably on first hit.
    - Fix `UAV_CMD_ABORT_SELF_DESTRUCT` and `AirburstWarhead` shoot-down to resolve warhead from `spec.warhead` OR `uav.payload_id`.
  - RQ-20 Puma (`uav_plugin.rs`):
    - In `handle_launch_order`: if `order.launcher_id == 0 && order.uav_spec_id == "rq20_puma"`, validate player holds `rq20_puma` or carries it while holding `uav_tablet`, consume `rq20_puma`, spawn Puma at player eye with `order.waypoints`, `order.target_pos`, `order.orbit_radius_m.clamp(45.0, 260.0)`, `order.default_cruise_alt_m.clamp(35.0, 220.0)`.
    - In `UAV_ACTION_HAND_LAUNCH_PUMA`: default to `orbit_center = origin + fwd_h * 110.0`, `orbit_radius_m = 90.0`, `default_cruise_alt_m = 75.0` (above launch Y) so quick throw enters a useful overhead recon orbit in ~12 s.
    - In `handle_uav_command`: support `UAV_CMD_RTH = 3` (retarget orbit/cruise back to operator launch/current pos for Puma & Mavic).
    - Allow `uav_tablet` to attach live camera feed (`EnterFeed`) to any friendly `rq20_puma` (and cycle through friendly UAVs).
  - Server tick perf (`uav_plugin.rs`):
    - Store `last_stream_chunk: Option<ChunkPos>` per viewing player; only `.insert(StrategicCameraView { center, radius: 8 })` when `last_stream_chunk` is `None` or Chebyshev distance `>= 2` chunks!
    - Skip `count_occluding_voxels` entirely when `uav.fiber_optic`; cache RF occlusion every 5 ticks (`sim_tick % 5 == uav.id % 5`).
    - Track `grounded: bool` per fiber node; skip raycast once grounded; cap ungrounded drop raycast to `64.0 m` (not `600.0 m`).
    - Pre-build per-tick `vehicle_bones` map once outside the UAV loop; skip `PeerUavVisualSyncMsg` when empty & previously empty, and gate `FiberFilamentSyncMsg` on active fiber UAVs.

- [ ] **Step 4: Verify Rust suite**
  - Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace --quiet`. Expected: PASS.

- [ ] **Step 5: Commit**
  - `git commit -m "fix(uav): reliable first-hit detonation, RQ-20 mission/tablet control, and server tick perf"`

---

### Task 4: Client Smooth FPV (`FPVtoMinecraft` Mode-2 + 128 Hz Prediction) & DJI Mavic Controls + Lag Elimination

**Files:**
- Create: `client/src/main/java/com/sector0/client/uav/FpvFlightPredictor.java`
- Modify: `client/src/main/java/com/sector0/client/uav/UavCameraState.java`
- Modify: `client/src/main/java/com/sector0/client/state/ClientWorldState.java`
- Modify: `client/src/main/java/com/sector0/client/uav/FiberFilamentRenderer.java`
- Modify: `client/src/main/java/com/sector0/client/uav/UavWorldRenderer.java`
- Modify: `client/src/main/java/com/sector0/client/uav/UavSignalShaderBridge.java`
- Modify: `client/src/main/java/com/sector0/client/Sector0ClientMod.java`
- Modify: `client/src/main/java/com/sector0/client/radio/RadioOpenAlMixer.java`
- Modify: `client/src/main/java/com/sector0/client/input/Sector0Keybinds.java`
- Modify: `client/src/main/java/com/sector0/client/mixin/CameraMixin.java`
- Test: `client/src/test/java/com/sector0/client/uav/FpvFlightPredictorTest.java`

**Interfaces:**
- Consumes: `Sector0Protocol.UavStateBatch(serverTick, entries)`, `UAV_PHASE_GROUNDED_IDLE = 11`, `FPV_FLAG_MOTORS_ARMED = 0x04`
- Produces:
  - `FpvFlightPredictor`: render-frame 128 Hz sub-stepped Betaflight `bfRate(1.15, 0.67, 0.0)` + 40 ms LPF + sticky W/S throttle (`0.4/s`) + smoothed A/D yaw (`ramp 2.0/s, decay 3.5/s`) + mouse pitch/roll (`* 0.067`) + smooth quaternion reconciliation with server state + `getLeftStickX/Y()`, `getRightStickX/Y()` for Task 7 stick overlay
  - Tick-anchored `UavClientEntity` interpolation (`serverTick * 50ms + smoothedClockOffsetNs`) with `Quaternionf.slerp`
  - Smooth zoom-scaled Mavic DJI controls (local yaw + gimbal pitch both scaled by `1 / zoomFactor`)

- [ ] **Step 1: Write failing Java tests (`FpvFlightPredictorTest.java`)**
  1. `bfRateMatchesReferenceModValues`: exact assertions matching `FPVtoMinecraft` (`0 -> 0`, `0.25 -> ~69.07`, `1.0 -> ~696.97`).
  2. `stickyThrottleRampsAndHoldsOnRelease`: holding W for `0.5s` advances throttle by `+0.20` and releasing W holds exact value; holding A ramps yaw at `2.0/s` and releasing decays toward `0` at `3.5/s`.
  3. `angularLpfPreventsInstantSnap`: sudden full mouse roll impulse over `16ms` produces smoothly ramped rate (`< 40%` of target on frame 1) and converges smoothly without overshoot.
  4. `mavicYawScalesWithZoom`: at `28×` zoom, Mavic yaw delta per degree mouse is `1/28` of `1×` zoom (matching gimbal pitch).
  5. `uavClientEntityClockAnchoringEliminatesJitter`: feeding irregular arrival intervals (`5ms`, `95ms`) for consecutive `serverTick`s produces monotonic smooth interpolated positions without clamping stall.

- [ ] **Step 2: Run test to verify failure**
  - Run `.\gradlew.bat test --tests com.sector0.client.uav.FpvFlightPredictorTest --no-daemon`.

- [ ] **Step 3: Implement `FpvFlightPredictor`, tick-anchored `UavClientEntity`, Mavic DJI controls & client lag fixes**
  - Implement `FpvFlightPredictor.java` with exact `FPVtoMinecraft` formulas (`bfRate`, `40 ms` LPF, `<= 1/128 s` sub-stepping, orthonormal 3D basis / quaternion rotation, sticky W/S throttle, ramped/decayed A/D yaw, Mouse X/Y roll/pitch, `25°` default camera uptilt adjustable via PgUp/PgDn, soft reconciliation toward server snapshot).
  - Update `UavCameraState.java` & `Sector0Keybinds.java`:
    - Default FPV mode = **Acro Mode-2** (`TAB` toggles smooth **Stabilized** mode). `N` (or ramping throttle > 0.10 while grounded) toggles `motors_armed` (`flags |= 0x04`).
    - Mavic (`MAVIC_GIMBAL`): smooth DJI controls — `W/S/A/D` smoothly ramped (`ramp 3.5/s, decay 5.0/s`), `Space/Shift` smooth vertical rate, `Mouse X/Y` BOTH scaled by `sensScale = 1.0f / currentZoomFactor()` with local client yaw prediction smoothly blended to server yaw!
    - Override FPV FOV smoothly to `110°` (default, matching crisp FPV awareness) and use `Quaternionf.slerp` instead of Euler `lerpAngleRad`.
  - Update `ClientWorldState.java` (`UavClientEntity`): anchor snapshot timestamps to `serverTick * 50_000_000L + smoothedClockOffsetNs` (identical to `VehicleClientEntity`) and interpolate orientation with `Quaternionf.slerp`.
  - Client lag fixes:
    - `UavSignalShaderBridge.resolveLivePostEffects`: omit `cinema_*` post-effect while any UAV camera feed is active so only `uav_signal` runs (no double fullscreen bloom/lighting pass!).
    - `FiberFilamentRenderer`: cache per-node terrain-drape Y and light level whenever `FiberFilamentSync` arrives (rebuild cache only on sync/dirty flag, NOT every render frame!).
    - `UavWorldRenderer`: use latched `Sector0WorldRenderer.frameTimeNs()` instead of raw `System.nanoTime()`.
    - `Sector0ClientMod` / `RadioOpenAlMixer`: early-return before OpenAL JNI & allocations when no radio is powered/receiving.

- [ ] **Step 4: Run full Java test suite**
  - Run `.\gradlew.bat test --no-daemon`. Expected: PASS.

- [ ] **Step 5: Commit**
  - `git commit -m "feat(client-uav): FPVtoMinecraft Mode-2 smooth physics, DJI Mavic controls, tick anchoring, and lag fixes"`

---

### Task 5: Mavic 3T Rear Battery Bay, Visible First-Person Held Drone Hands & `shahed_136`/`lancet_3` Icons + Creative Parity

**Files:**
- Modify: `assets/uav/mavic_3t/mavic_3t.geo.json`
- Modify: `client/src/main/java/com/sector0/client/uav/UavWorkbenchPipRenderer.java`
- Modify: `client/src/main/java/com/sector0/client/uav/UavWorkbenchScreen.java`
- Modify: `client/src/main/java/com/sector0/client/uav/UavWorldRenderer.java`
- Modify: `client/src/main/java/com/sector0/client/radio/EquipmentWorldRenderer.java`
- Modify: `client/src/main/java/com/sector0/client/radio/EquipmentAssetRegistry.java`
- Modify: `client/src/main/resources/assets/sector0/lang/en_us.json`
- Modify: `client/src/main/resources/assets/sector0/lang/ru_ru.json`
- Create: `client/src/main/resources/assets/sector0/items/{shahed_136,lancet_3}.json`
- Create: `client/src/main/resources/assets/sector0/models/item/{shahed_136,lancet_3}.json`
- Create: `client/src/main/resources/assets/sector0/textures/item/{shahed_136,lancet_3}.png` (32×32 pixel-art orthographic renders)
- Modify: `client/src/test/java/com/sector0/client/CreativeInventoryParityTest.java`
- Modify: `client/src/test/java/com/sector0/client/hud/VehicleHologramAndHudTest.java`
- Modify/Add test: `client/src/test/java/com/sector0/client/uav/UavWorkbenchAndDeckTest.java`

**Interfaces:**
- Consumes: `ITEM_ID_SHAHED_136`, `ITEM_ID_LANCET_3` from Task 2
- Produces:
  - `mavic_3t.geo.json` `"battery"` bone (`parent: "body"`, `pivot: [0, 1.38, 2.82]`) containing `battery_tail`, `bat_latch_right`, `bat_latch_left`, `bat_led_bar`, `bat_pwr_btn`
  - `EquipmentAssetRegistry.ID_SHAHED_136`, `ID_LANCET_3`, `CREATIVE_EQUIPMENT_ITEM_IDS` (21 items)
  - Visible 1st-person hands gripping all two-handed UAVs/controllers/launchers in `EquipmentWorldRenderer`

- [ ] **Step 1: Write failing tests**
  - Update `CreativeInventoryParityTest`: assert `21` equipment items including `shahed_136` and `lancet_3` with assets, icons, and EN/RU translations.
  - Add test in `UavWorkbenchAndDeckTest`:
    1. `mavic_3t.geo.json` has dedicated `"battery"` bone with rear bounds (`Z >= 2.3`, `Y <= 2.1`, NOT perched on top of RTK `Y > 3.0`).
    2. `UavWorkbenchPipRenderer` resolves `mavic_3t` battery slot anchor in the rear (`z > 2.0, y < 2.2`, normal `(0, 0, 1)`) and hides `"battery"` bone when uninstalled rather than drawing a top FPV LiPo.
    3. First-person two-handed arm projection check (pure math helper extracted from `EquipmentWorldRenderer` verifying both left & right wrist/forearm centers project inside visible viewport `ndcY > -0.95 && ndcY < 0.0`, `|ndcX| < 0.95`!).

- [ ] **Step 2: Run tests to verify failure**
  - Run `.\gradlew.bat test --tests com.sector0.client.CreativeInventoryParityTest --tests com.sector0.client.uav.UavWorkbenchAndDeckTest --no-daemon`.

- [ ] **Step 3: Implement Mavic rear battery bone, 1P gripping hands, and `shahed_136`/`lancet_3` assets**
  - Split `mavic_3t.geo.json`'s 5 rear battery cubes into bone `"battery"` (`parent: "body"`, `pivot: [0, 1.38, 2.82]`). Update `UavWorkbenchPipRenderer` so `mavic_3t` battery anchor is rear-facing (`(0, 1.38, 2.95)`, normal `(0, 0, +1)`), slides along `+Z` during install animation, and toggles the native `"battery"` bone cleanly (NO virtual FPV LiPo on top of RTK!). Also make `isSlotAccessibleForPitch` / yaw check accept viewing Mavic from the rear/side (or gentle pitch range) so sliding the rear battery in feels natural!
  - Fix `EquipmentWorldRenderer.submitTwoHandedForearms(...)`: compute visible, ergonomic left & right forearm poses anchored directly to the held item's side grips inside the item's own `poseStack` (with per-category grip offsets for quads, fixed-wing Puma, controllers/tablets, launchers, and `ew_jammer_dome`) so both arms & fists clearly grip the drone/controller on-screen (zero floating in midair!), while keeping `25c5b76` medical hand code completely untouched.
  - Generate crisp 32×32 pixel-art icons for `shahed_136.png` and `lancet_3.png` from their `.geo.json` + `.png` textures, visually inspect both via `read_file`, add `items/*.json`, `models/item/*.json`, EN/RU translations, register in `EquipmentAssetRegistry` (`CREATIVE_EQUIPMENT_ITEM_IDS`, `TWO_HANDED_ITEM_IDS`, vanilla proxies `PHANTOM_MEMBRANE` / `FEATHER`).

- [ ] **Step 4: Run Java tests & UTF-8 BOM check**
  - Run `.\gradlew.bat test jar --no-daemon` and verify no BOM in `en_us.json`/`ru_ru.json`. Expected: PASS.

- [ ] **Step 5: Commit**
  - `git commit -m "feat(uav-models): Mavic rear slide-in battery bay, visible 1P drone grip hands, and standalone Shahed/Lancet items"`

---

### Task 6: Look-At Launcher Raycast + Tank-Style Floating Prompt Cloud, Ground Placement UX & RQ-20 Tablet Mission UI

**Files:**
- Modify: `client/src/main/java/com/sector0/client/input/Sector0Keybinds.java`
- Modify: `client/src/main/java/com/sector0/client/hud/Sector0HudRenderer.java`
- Modify: `client/src/main/java/com/sector0/client/uav/UavLauncherControlScreen.java`
- Modify: `client/src/main/java/com/sector0/client/uav/UavMissionScreen.java`
- Modify: `client/src/main/java/com/sector0/client/uav/UavClientState.java` (or state holder exposing aimed launcher/drone hit point to HUD)
- Test: `client/src/test/java/com/sector0/client/uav/UavLauncherRaycastAndUiTest.java`

**Interfaces:**
- Consumes: `UAV_ACTION_PLACE_QUAD_GROUND = 6`, `UAV_CMD_RTH = 3`, `ID_SHAHED_136`, `ID_LANCET_3`, `UavLaunchOrderMsg(launcher_id = 0)`
- Produces:
  - `raycastLookTargetLauncher(worldState, player, maxDist)` (OBB/AABB hit + block occlusion check)
  - Tank-style `renderVehicleCallout(...)` floating prompt bubble for aimed launchers & grounded friendly drones
  - Ground-placement right-click flow for `fpv_quad_10`/`mavic_3t` + controller/goggles/tablet connect & disconnect flow
  - `UavMissionScreen` RQ-20 Puma route planning, hand-launch order, camera connect & RTH controls

- [ ] **Step 1: Write failing tests (`UavLauncherRaycastAndUiTest.java`)**
  1. `launcherRaycastOnlyMatchesWhenLookingDirectlyAtLauncher`: looking straight at launcher within 4.5 m returns hit + 3D anchor point; looking 45° away or with back turned at 2.0 m returns `null`.
  2. `launcherCanPackUpWhenEmptyOrArmed`: `UavLauncherControlScreen.canPackUp` returns `true` for both `STATE_EMPTY` and `STATE_ARMED`, `false` during `STATE_FIRING` / `STATE_RELOADING`.
  3. `uavMissionScreenAllowsRq20RouteWithoutGroundLauncher`: selecting held `rq20_puma` enables waypoint/orbit launch order with `launcher_id == 0`.

- [ ] **Step 2: Run test to verify failure**
  - Run `.\gradlew.bat test --tests com.sector0.client.uav.UavLauncherRaycastAndUiTest --no-daemon`.

- [ ] **Step 3: Implement look-at raycast, floating callout cloud, ground placement UX & RQ-20 tablet UI**
  - Replace blind distance `findNearestFriendlyLauncher` in `Sector0Keybinds.java` with OBB/AABB raycast + block-occlusion check (`maxDist = 4.5 m`); store aimed launcher + 3D hit point so `Sector0HudRenderer` renders the exact tank-style floating prompt cloud via `renderVehicleCallout(...)` (`CALLOUT_ANCHOR_LATCH`)!
  - Same look-at raycast + floating callout for grounded/recoverable friendly drones (`[E] Подобрать`, plus status label `НА ЗЕМЛЕ — ПОДКЛЮЧИТЬСЯ ПУЛЬТОМ [V]`).
  - Hide medical/hotbar HUD in `Sector0HudRenderer` when `UavLauncherControlScreen` is open (matching `UavWorkbenchScreen`).
  - When holding `fpv_quad_10` or `mavic_3t` (armed with battery) and pressing right-click while looking at a solid block within 6 m: send `UAV_ACTION_PLACE_QUAD_GROUND (6)` (places on ground instead of instant takeoff!). When holding `fpv_controller`/`fpv_goggles`/`mavic_rc`/`uav_tablet`, pressing `V` or right-click connects to the nearest/linked friendly drone (`EnterFeed`).
  - Update `UavLauncherControlScreen`: reload button shows whether player holds/carries matching `shahed_136`/`lancet_3` item and sends `LAUNCHER_INTERACT_RELOAD_DRONE`; allow `canPackUp()` for empty and armed launchers.
  - Update `UavMissionScreen`: add RQ-20 Puma hand-launch mission mode (when player carries `rq20_puma` and opens `uav_tablet` — no launcher needed!), allow placing waypoints/orbit/altitude on the map and clicking Launch (`UavLaunchOrderMsg(launcher_id = 0, "rq20_puma", ...)`), plus live camera connect (`[КАМЕРА]`), retarget (`[НОВАЯ ЦЕЛЬ]`), and `[ВОЗВРАТ / RTH]` (`UAV_CMD_RTH = 3`) for active RQ-20s! Clamp top warning banners so they never overlap top-left chips on narrow windows.

- [ ] **Step 4: Run full Java test suite**
  - Run `.\gradlew.bat test --no-daemon`. Expected: PASS.

- [ ] **Step 5: Commit**
  - `git commit -m "feat(uav-ux): look-at launcher raycast & tank callout bubble, ground drone placement, and RQ-20 tablet missions"`

---

### Task 7: Mavic 3T OcuSync Digital Camera Shader & Full DJI Tactical HUD + FPV Stick Overlay

**Files:**
- Modify: `client/src/main/resources/assets/sector0/shaders/post/s0_uav_signal.fsh`
- Modify: `client/src/main/java/com/sector0/client/uav/UavSignalShaderBridge.java`
- Modify: `client/src/main/java/com/sector0/client/uav/UavHudOverlay.java`
- Test: `client/src/test/java/com/sector0/client/uav/UavSignalAndHudTest.java`

**Interfaces:**
- Consumes: `FpvFlightPredictor.getLeftStickX/Y()`, `getRightStickX/Y()`, `UavCameraState` zoom/gimbal/telemetry
- Produces:
  - Always-on OcuSync digital video-link baseline in `s0_uav_signal.fsh` Mode 2 (resolution quantization + subtle 4:2:0 chroma/macroblock texture + CMOS ISO grain + camera contrast, worsening smoothly as `linkQ` drops) and subtle baseline analog texture in Mode 1
  - Tactical DJI Pilot 2 HUD for Mavic 3T (`gimbal pitch ladder`, `SPD`/`V/S`/`ALT`/`DIST` telemetry, `EO`/`FLIR` & zoom scale, non-overlapping narrow-screen layout, `[I] EXIT` hint)
  - Compact Betaflight-style dual stick box overlay on FPV HUD

- [ ] **Step 1: Write failing tests (`UavSignalAndHudTest.java`)**
  1. `s0_uav_signal.fsh` Mode 2 contains baseline digital resolution quantization / chroma subsampling / CMOS grain outside the `bad > 0.14` branch (so Mavic feed is visibly camera-transmitted even at `linkQ = 1.0`).
  2. `UavSignalShaderBridge` produces non-zero baseline digital compression uniform at `linkQ = 1.0` for `MAVIC_GIMBAL`.
  3. HUD layout geometry helper guarantees top-left Mavic status pill and center compass ribbon never overlap even at narrow `screenW = 360` and jitter offsets stay clamped within screen bounds.

- [ ] **Step 2: Run test to verify failure**
  - Run `.\gradlew.bat test --tests com.sector0.client.uav.UavSignalAndHudTest --no-daemon`.

- [ ] **Step 3: Implement Mavic OcuSync shader baseline, DJI HUD, and FPV stick overlay**
  - In `s0_uav_signal.fsh`:
    - Mode 2/3 (`MAVIC_GIMBAL` / `PUMA_GIMBAL` / `LANCET_NOSE`): apply an always-on OcuSync digital camera pass even at `linkQ = 1.0`: subtle virtual sensor pixel grid (`~640×360` baseline scaling down to `240×135` as `linkQ -> 0`), subtle 4:2:0 horizontal chroma softening + faint 8×8 DCT luma quantization + subtle animated CMOS ISO grain + gentle lens chromatic edge tint + slightly cooler/compressed digital camera curve. Keep existing macroblock tears / chroma faults escalating when `linkQ < 0.85`.
    - Mode 1 (`FPV_CAM`): add mild always-on analog composite softness + subtle static floor (`0.035`) + slight NTSC/PAL chroma shift even at `linkQ = 1.0`.
  - In `UavHudOverlay.java`:
    - Overhaul Mavic 3T HUD into a crisp DJI Pilot 2 tactical frame: corner camera brackets, center tactical reticle + dynamic zoom frame, compact top telemetry bar (responsive width clamping so zero collisions on narrow windows), right vertical gimbal pitch ladder (`0°..-90°`) with live marker + AGL/ballistic `T_fall`/ordnance counter, bottom-left `SPD / V/S / ALT / DIST` + battery/link bars + remaining flight timer `MM:SS`, clean bottom control strip including `[I] ВЫХОД`. Clamp all jitter-shifted elements inside `[4, screenW - 4]`.
    - Add clean dual stick-position crosshair boxes at bottom-center of FPV HUD driven by `FpvFlightPredictor.getLeftStickX/Y()` and `getRightStickX/Y()` (just like `FPVtoMinecraft`'s `StickHudOverlay`!).

- [ ] **Step 4: Run Java tests & jar build**
  - Run `.\gradlew.bat test jar --no-daemon`. Expected: PASS.

- [ ] **Step 5: Commit**
  - `git commit -m "feat(uav-hud): Mavic OcuSync digital camera shader, DJI Pilot tactical HUD, and FPV stick overlay"`

---

### Task 8: Drone Explosion Camera Shake + First-Stage Mild Concussion Onset Tinnitus

**Files:**
- Modify: `client/src/main/java/com/sector0/client/vfx/BlastWaveScheduler.java`
- Modify: `client/src/main/java/com/sector0/client/vfx/CameraShakeController.java`
- Modify: `client/src/main/java/com/sector0/client/vfx/ConcussionController.java`
- Modify: `client/src/main/java/com/sector0/client/audio/ConcussionAudioMixer.java`
- Modify: `client/src/main/java/com/sector0/client/mixin/CameraMixin.java`
- Test: `client/src/test/java/com/sector0/client/vfx/DroneExplosionShakeAndConcussionTest.java`

**Interfaces:**
- Consumes: `CONCUSSION_MILD_ONSET_MIN_KPA = 0.85f` / `concussion_mild_onset_01` contract from Task 1, `BlastWaveEvent.SOURCE_SHAHED_DETONATION = 4`, `Sector0AudioEngine.CONCUSSION_RING`
- Produces:
  - Seismic shock enabled for `SOURCE_SHAHED_DETONATION`
  - Punchy small-charge nearby blast trauma & directional kick (`>= 1.2°` peak shake for FPV/VOG-17 within `8 m`)
  - Operator-nearby blast shake blended into active UAV camera pose in `CameraMixin`
  - `ConcussionController` first-onset mild concussion (`0.85..2.8 kPa`) state + `ConcussionAudioMixer` initial subtle concussion whine (`wasClean -> onsetPulse`, pitch `1.08f`, vol `0.18..0.38`, `3.5–5.5 s` smooth decay)

- [ ] **Step 1: Write failing tests (`DroneExplosionShakeAndConcussionTest.java`)**
  1. `shahedDetonationTriggersStage1SeismicShock`: `BlastWaveScheduler` schedules Stage-1 seismic arrival for `SOURCE_SHAHED_DETONATION` (`45 kg` TNT at `40 m`).
  2. `nearbyFpvAndVogExplosionsProduceVisibleCameraKickAndTremor`: `CameraShakeController.onBlastWaveArrival` for VOG-17 (`0.02 kg` at `5 m`) and FPV OG-7V (`0.28 kg` at `10 m`) produces peak pitch/roll shake `>= 1.2°` (instead of `< 0.3°`).
  3. `firstMildBlastFromZeroTriggersOnsetTinnitusWithoutHeavyBlur`: applying `1.5 kPa` blast when `ConcussionController` starts at `0.0` sets `mildOnsetActive() == true`, emits a fresh onset tinnitus pulse (`consumeOnsetTinnitusStrength() > 0.15f`), and keeps heavy visual concussion `intensity() == 0.0f`; a second blast while already concussed does NOT re-fire the clean-onset-only pulse.
  4. `strongBlastFromZeroTriggersBothOnsetCueAndFullConcussion`: applying `10.0 kPa` from `0.0` triggers onset ring AND full `intensity() > 0.3f`.

- [ ] **Step 2: Run test to verify failure**
  - Run `.\gradlew.bat test --tests com.sector0.client.vfx.DroneExplosionShakeAndConcussionTest --no-daemon`.

- [ ] **Step 3: Implement blast shake fixes & first-stage mild concussion onset tinnitus**
  - `BlastWaveScheduler.java`: accept `event.sourceKind() == BlastWaveEvent.SOURCE_EXPLOSION || event.sourceKind() == BlastWaveEvent.SOURCE_SHAHED_DETONATION` for Stage-1 seismic shock; also relax small-charge overpressure suppression for close-range (`< 18 m`) tactical warheads so nearby FPV/grenade blasts deliver realistic impulse.
  - `CameraShakeController.java`: in `onBlastWaveArrival`, add close-range blast kick & tremor floor scaled smoothly by overpressure (`P >= 1.0 kPa`) so FPV warheads and VOG/HEDP drops within `15 m` give crisp, unmistakable punch without over-shaking distant artillery; expose `sampleOperatorBlastOverlay(dtS)` returning the active blast kick/tremor deltas.
  - `CameraMixin.java`: when `uavCam.isActive()`, blend operator-body blast shake (`sampleOperatorBlastOverlay`) onto the UAV camera angles whenever an explosion hits near the operator's physical position!
  - `ConcussionController.java`: track `mildOnsetIntensity` (`0.0..1.0`, decays linearly/exponentially over `4.5 s`), `pendingOnsetPulse` (set ONLY when `wasClean == true` and `overpressureKpa >= 0.85f`). Keep heavy visual blur/flash tied to `intensity` (`>= 2.8 kPa`) so Stage-0 mild concussion feels like crisp initial ear-ringing without blinding the player.
  - `ConcussionAudioMixer.java`: consume `pendingOnsetPulse` / `mildOnsetIntensity` to play a subtle, realistic high-pitched concussion whine (`Sector0AudioEngine.CONCUSSION_RING` at clean tinnitus pitch `1.08f`, volume `0.18..0.38` fading smoothly to `0` over `3.5..5.5 s`, never getting stuck looping) even when `intensity <= 0.08f`.

- [ ] **Step 4: Run full Java + Rust verification**
  - Run `.\gradlew.bat test jar --no-daemon` and `cargo test --workspace --quiet`. Expected: PASS.

- [ ] **Step 5: Commit**
  - `git commit -m "feat(vfx-audio): drone blast camera shake and first-stage mild concussion onset tinnitus"`
