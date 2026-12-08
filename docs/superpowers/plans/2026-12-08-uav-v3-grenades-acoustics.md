# UAV Overhaul v3, 2-Hand Grenades & Physical UAV Acoustics Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Eliminate server freezes/flight teleports, guarantee FPV/Mavic detonations & X-Ray hitcam, add real-time launcher timers, recon auto-spotting, simplified RQ-20 UI, unclipped 1P IK grips, realistic 2-hand RMB grenade animations, and physically accurate OpenAL EFX UAV sound propagation.

**Architecture:** Six clean, decoupled tasks extending existing Rust (`sector0_server`, `Cargo.toml`) and Java (`client`) subsystems with zero breaking wire-protocol changes. Each task has its own TDD unit/E2E suite and clear cross-task interfaces.

**Tech Stack:** Rust 2024 (`bevy_ecs`, `glam`, `mcrs_*`, `sector0_*`), Java 25 (Fabric Loom 1.19.7, JOML, LWJGL OpenAL EFX, JUnit 5).

**Spec:** `docs/superpowers/specs/2026-12-08-uav-v3-grenades-acoustics-design.md`

## Global Constraints
- Zero breaking changes to `sector0_protocol` binary wire format or existing golden fixtures.
- `Sector0AudioEngine.LowPassFilterAccess` uses exact signature `void sector0$setLowPass(float gainHf);` and `ChannelMixin` implements it cleanly on `Channel` (no-op when `ALC_EXT_EFX` unavailable, filter cleaned up on `destroy()`).
- Creative Inventory Contract (`21` equipment items, UTF-8 no-BOM EN/RU lang) must remain green.
- Every task must run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, targeted/full `cargo test`, and/or `client/gradlew.bat test jar --no-daemon` as applicable before committing.

## Review Focus
1. **Armed FPV slamming into ground on empty battery or outside loaded chunks:** must STILL detonate mounted warhead and trigger blast/X-Ray (never silently dropped by `step_events_fuel_exhausted`), and camera must hold ~0.65 s flash/static before snapping back to operator body.
2. **Timed grenade (`M67`/`F1`) or `VOG-17` dropped from Mavic onto a tank:** must trigger vehicle hit resolution + `XRayHit` on both direct/OBB impact and close-proximity detonation on/beside hull/turret, never vanishing silently.
3. **Grenade cancel mid-pull vs cooked slot-switch:** switching hotbar slot while holding RMB *before* LMB cook must send `CancelPin` and smoothly reinsert pin without throwing; switching slot *after* LMB cook must NOT cancel an already-cooking server grenade.
4. **High-speed Shahed / high-altitude FPV across chunk boundaries:** `UavChunkTicketTracker` must not drop active tickets prematurely or churn every single column crossing, and `UavClientEntity` must extrapolate smoothly without freezing or snapping back on >250 ms server jitter.
5. **UAV EFX audio safety on non-EFX audio drivers & camera switching:** `ChannelMixin` must safely no-op if `AL.getCapabilities()` is null or `!ALC_EXT_EFX`, `RetardedLoopSound` volume compensation must never exceed `1.0f` or produce NaN near `d -> maxRange`, and listener stays anchored to operator body in UAV cam.

---

### Task 1: Eliminate Server Tick Freezes, Flight Micro-Teleports & Prep Desync

**Files:**
- Modify: `Cargo.toml:20-39`
- Modify: `crates/sector0_server/src/uav_plugin.rs:120-165, 840-905, 4590-4635, 5515-5535, 6640-6755`
- Modify: `client/src/main/java/com/sector0/client/net/Sector0Network.java:40-55`
- Modify: `client/src/main/java/com/sector0/client/state/ClientWorldState.java:740-935`
- Modify: `client/src/main/java/com/sector0/client/input/Sector0Keybinds.java:2945-2990`
- Test: `crates/sector0_server/tests/uav_lifecycle_e2e.rs`
- Test: `client/src/test/java/com/sector0/client/uav/UavCameraAndInputTest.java`

**Interfaces:**
- Produces: `UavChunkTicketTracker::sync_uavs` (with 1-chunk hysteresis + 3×3 neighborhood); `ClientWorldState.UavClientEntity.sampleAtFrameNs(long)` (smooth velocity extrapolation up to `160 ms`, adaptive clock slew without `250 ms` ring wipe or `1 ms` burst squashing); `Sector0Keybinds` clearing `Sector0ClientMod.clearLocalPreppedDroneConfig()` on ground placement / Puma hand-launch.

- [ ] **Step 1: Write failing Rust & Java tests**
  - In `crates/sector0_server/tests/uav_lifecycle_e2e.rs`, add test `uav_chunk_ticket_tracker_uses_hysteresis_and_3x3_ring` verifying moving within 1 chunk of anchor performs 0 ticket churn and moving 2+ chunks adds new 3×3 tickets before removing old ones without leaks.
  - In `client/src/test/java/com/sector0/client/uav/UavCameraAndInputTest.java`, add tests:
    - `uavClientEntityExtrapolatesSmoothlyDuringPacketStallAndSurvives300msJitterWithoutRingWipe` (asserting non-zero forward extrapolation up to `160 ms`, clamping past `160 ms`, no ring wipe on `350 ms` stall, and monotonic smooth interpolation when a burst of 3 ticks arrives together).
    - `groundPlacementClearsLocalPreppedDroneConfig` (asserting `clearLocalPreppedDroneConfig()` runs after ground placement).

- [ ] **Step 2: Run tests to verify they fail**
  - Run: `cargo test -p sector0_server --test uav_lifecycle_e2e uav_chunk_ticket_tracker_uses_hysteresis --quiet` and `gradlew.bat test --tests com.sector0.client.uav.UavCameraAndInputTest`
  - Expected: FAIL.

- [ ] **Step 3: Optimize dev dependencies in `Cargo.toml` and server UAV hot paths in `uav_plugin.rs`**
  - In `Cargo.toml`: add `[profile.dev.package."*"] opt-level = 2` and `opt-level = 3` overrides for `mcrs_minecraft_vanilla_worldgen`, `mcrs_minecraft_light_engine`, `mcrs_voxel`, `mcrs_minecraft_chunk` (keeping `symphonia*` at `3`).
  - In `uav_plugin.rs`:
    - Update `UAV_CAMERA_STREAM_RADIUS = 7`, `UAV_CAMERA_STREAM_HYSTERESIS_CHUNKS = 3`.
    - Update `UavChunkTicketTracker` to anchor each UAV to its last chunk center `(cx, cz)`, only re-anchoring when `max(|nx - cx|, |nz - cz|) >= 2`, maintaining a ref-counted `3×3` ticket ring (`dx, dz in -1..=1`), adding all new tickets before removing expired ones.
    - Cap `step_fiber_node_ground_drape` to `MAX_FIBER_DRAPE_RAYS_PER_TICK = 6` ungrounded nodes per tick (round-robin or oldest-first) so high-altitude fiber flights stay O(1).
    - Cap `uav_post_tick_sync` AGL raycast to `220.0 m` (`raycast_ground_surface_y_bounded(..., 220.0)`).

- [ ] **Step 4: Smooth client `UavClientEntity` interpolation & fix prep state sync**
  - In `Sector0Network.java`: pass render-thread `System.nanoTime()` when invoking `worldState.apply(msg, System.nanoTime())` inside `context.client().execute(...)` (instead of capturing `arrivalNs` on the Netty thread).
  - In `ClientWorldState.java` (`UavClientEntity`):
    - Raise `CLOCK_RESET_THRESHOLD_NS` from `250 ms` to `1_500_000_000L` (`1.5 s`), using smooth adaptive clock slew (`alpha = 0.14` when `|err| > 40 ms`, `0.06` otherwise) without wiping `ringSize`.
    - When burst packets arrive with `rawServerTick > lastServerTick`, space `timelineNs = Math.max(targetTimelineNs, last.timelineNs() + (tickDelta * 50_000_000L) / 2)` (preserving smooth playback instead of `1 ms` squashing).
    - In `sampleAtFrameNs` / `sampleAtRenderNs`, when `renderTimeNs > last.timelineNs()`, extrapolate position linearly using `last.entry().vel()` clamped to `MAX_EXTRAPOLATION_S = 0.16f` (`160 ms`) with smooth damping (`u = dt / max; pos += vel * (dt * (1 - 0.35 * u))`).
  - In `Sector0Keybinds.java`: call `Sector0ClientMod.clearLocalPreppedDroneConfig()` immediately after sending `UAV_ACTION_PLACE_QUAD_GROUND` or `HandLaunchPuma` (`action = 2`).

- [ ] **Step 5: Run Rust & Java tests, clippy, fmt and commit**
  - Run: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test -p sector0_server --test uav_lifecycle_e2e --quiet`, `client/gradlew.bat test --no-daemon`.
  - Commit: `perf(uav): optimize dev deps, stabilize chunk tickets, extrapolate client UAV smoothing, and sync prep reset`

---

### Task 2: Reliable FPV/Mavic Detonations, Full UAV/Drop X-Ray Hitcam & Real-Time Launcher Timer

**Files:**
- Modify: `crates/sector0_server/src/uav_plugin.rs:1308-1538, 5060-5085, 5535-5580, 5775-6320, 6675-6700`
- Modify: `client/src/main/java/com/sector0/client/state/ClientWorldState.java:654-740`
- Modify: `client/src/main/java/com/sector0/client/uav/UavLauncherControlScreen.java:300-315, 610-630`
- Modify: `client/src/main/java/com/sector0/client/hud/Sector0HudRenderer.java:1340-1365`
- Modify: `client/src/main/java/com/sector0/client/uav/UavCameraState.java:585-625`
- Modify: `client/src/main/java/com/sector0/client/uav/UavHudOverlay.java:490-650`
- Test: `crates/sector0_server/tests/uav_lifecycle_e2e.rs`
- Test: `client/src/test/java/com/sector0/client/uav/UavLauncherRaycastAndUiTest.java`
- Test: `client/src/test/java/com/sector0/client/uav/UavSignalAndHudTest.java`

**Interfaces:**
- Produces: `resolve_proximity_or_direct_vehicle_ordnance_hit(...)` in `uav_plugin.rs` emitting `XRayHit` to `owner_entity` across direct, OBB fallback, manual FPV detonate, timed dropped grenades, and close-proximity blasts; real-time 5 Hz `UavLauncherState` sync + client `UavLauncherClientState.estimatedRemainingSeconds(float totalDurationS)`; FPV `0.65 s` detonation impact hold in `UavCameraState` + armed/unarmed payload HUD badge.

- [ ] **Step 1: Write failing Rust & Java tests**
  - In `crates/sector0_server/tests/uav_lifecycle_e2e.rs`, add tests:
    - `armed_fpv_ground_impact_detonates_even_when_battery_exhausted`
    - `manual_fpv_detonation_and_mavic_drops_emit_xray_hit_on_vehicle` (testing manual FPV detonate near tank, `vog_17_drop` / `hedp_drop_mun` drop on tank turret/OBB, AND timed `m67_frag_grenade` drop on tank all producing `ServerMessage::XRayHit` to operator!)
    - `launcher_reload_broadcasts_realtime_progress_ticks` (verifying `UavLauncherState` broadcasts intermediate `0.0 < reload_progress < 1.0` updates during reload, not only `0.0` and `1.0`).
  - In `client/src/test/java/com/sector0/client/uav/UavLauncherRaycastAndUiTest.java`, add test `launcherClientStateExtrapolatesReloadProgressAndRemainingSecondsSmoothly`.
  - In `client/src/test/java/com/sector0/client/uav/UavSignalAndHudTest.java`, add test `fpvWarheadDetonationHoldsCameraBrieflyAndFormatsPayloadStatusBadge`.

- [ ] **Step 2: Run tests to verify they fail**
  - Expected: FAIL.

- [ ] **Step 3: Implement server detonation, X-Ray coverage & real-time launcher timer in `uav_plugin.rs`**
  - In ground fallback (`uav_plugin.rs:5989`): allow armed `fpv_quad_10` with non-empty `payload_id` (`impact_speed_mps >= min_spd || q.warhead_armed`) to detonate even when `step_events_fuel_exhausted` is true!
  - In `apply_vehicle_ordnance_hit`: if initial `resolve_vehicle_hit(..., prev, seg_dir, ...)` returns `None` (e.g. OBB fallback or grazing proximity), compute a secondary probe ray from `entry_world - dir_to_center * 0.4` aimed directly toward the vehicle's nearest armor plate/hull center so `resolve_vehicle_hit` reliably evaluates armor/module damage and sends `XRayHit` to `owner_entity`!
  - Add helper `apply_proximity_vehicle_ordnance_hits(...)` that checks vehicles within `blast_radius_m + 1.5 m` of detonation center and invokes `apply_vehicle_ordnance_hit` on the closest affected vehicle (preventing double-hit if direct vehicle hit already ran). Call it on:
    - Manual FPV detonation (`LMB`, `uav_plugin.rs:5542-5574`).
    - Timed dropped grenades (`m67`, `f1`) on fuze detonation (`6221-6261`).
    - Voxel/ground/character impacts of armed FPV / Lancet / Shahed / impact drops near a vehicle.
  - Add `sweep_uav_vehicle_obb_fallback` to dropped munition vehicle detection (`6103-6122`).
  - In `queue_ordnance_detonation`: compute `overpressure_plate_max_mm` (`ord.pen_0deg_mm.max(if ord.blast_power >= 2.0 { 10.0 } else { 6.0 })`) and `overpressure_reach_m` (`(ord.blast_radius_m * 0.85).clamp(1.8, 5.0)`) instead of hardcoded `0.0`.
  - In `step_launchers_and_uavs` (`5066-5078`): while `l.deploy_remaining_s > 0.0 || l.reload_remaining_s > 0.0`, set `l.dirty = true` every `4` ticks (`ctx.intel.server_tick() % 4 == 0`) so clients receive 5 Hz live progress.

- [ ] **Step 4: Implement client real-time launcher countdown, FPV impact hold & payload badge**
  - In `ClientWorldState.java` (`UavLauncherClientState`): add `step(float dtSeconds, float reloadDurationS, float deployDurationS)` smoothly advancing `reloadProgress` toward `1.0f` during `STATE_RELOADING`, plus `formatReloadStatus(float durationS)` returning e.g. `"42% (~8.7 с)"`.
  - Update `UavLauncherControlScreen.java` and `Sector0HudRenderer.renderUavLauncherCallout` to display live `%` and remaining seconds.
  - In `UavCameraState.java`: on `UavDespawn` with `warheadDetonated == true` for the active FPV/Lancet/Shahed, keep the camera frozen at the detonation point with `impactStaticHoldRemainingS = 0.65f` (rendering heavy static/flash) before automatically calling `detachFromServer()` once the timer expires (or immediately on `[I]`/`Esc`).
  - In `UavHudOverlay.java`: show a concise payload status pill in FPV (`БЧ: ПГ-7ВЛ` / `БЧ: ОГ-7В` / `БЕЗ БЧ [Shift+ПКМ]`) and Mavic (`СБРОС: ВОГ-17 ×2` / `БЕЗ СБРОСА`).

- [ ] **Step 5: Run Rust & Java tests, clippy, fmt and commit**
  - Commit: `fix(uav): guarantee FPV/drop detonations and vehicle X-Ray hitcam, add real-time launcher timer`

---

### Task 3: Recon Drone Auto-Spotting Underneath & Simplified RQ-20 Puma Mission Screen

**Files:**
- Modify: `crates/sector0_server/src/intel_plugin.rs:140-210`
- Modify: `crates/sector0_server/src/uav_plugin.rs:5040-5160, 6620-6710`
- Modify: `client/src/main/java/com/sector0/client/uav/UavHudOverlay.java:580-815, 890-980`
- Modify: `client/src/main/java/com/sector0/client/map/ArtilleryWorldOverlayRenderer.java:755-840`
- Modify: `client/src/main/java/com/sector0/client/uav/UavMissionScreen.java:750-960, 1745-2040`
- Test: `crates/sector0_server/tests/uav_lifecycle_e2e.rs`
- Test: `client/src/test/java/com/sector0/client/uav/UavLauncherRaycastAndUiTest.java`
- Test: `client/src/test/java/com/sector0/client/uav/UavMissionPlannerTest.java`
- Test: `client/src/test/java/com/sector0/client/uav/UavSignalAndHudTest.java`

**Interfaces:**
- Produces: `TacticalIntelState::record_recon_auto_spot(team_id: u8, unit_id: u32, pos: DVec3, ttl_s: f32)`; `UavHudOverlay.projectReconTargetBrackets(...)`; `ArtilleryWorldOverlayRenderer` spotted-vehicle 3D highlight markers; streamlined RQ-20 `UavMissionScreen` button layout & plain-LMB orbit placement.

- [ ] **Step 1: Write failing Rust & Java tests**
  - In `crates/sector0_server/tests/uav_lifecycle_e2e.rs`, add test `recon_drones_auto_spot_vehicles_underneath_within_radius` verifying airborne `rq20_puma` and `mavic_3t` automatically add vehicles within ground radius underneath them into `TacticalIntelState` (respecting smoke occlusion and skipping out-of-radius or knocked-out vehicles).
  - In `client/src/test/java/com/sector0/client/uav/UavMissionPlannerTest.java` and `UavLauncherRaycastAndUiTest.java`:
    - Verify plain `LMB` click on RQ-20 map directly sets/moves orbit center (`targetPos`) instead of only adding transit waypoints.
    - Verify RQ-20 pre-launch button set contains only `[alt_down, alt_up, orbit_r, exec("ЗАПУСТИТЬ RQ-20"), clear]` (plus `deck` if opened from launcher), and in-flight RQ-20 contains ONLY `[take_cam, exec("ПЕРЕНЕСТИ ОРБИТУ"), rth]` (zero dead alt/radius/clear/strike buttons).
  - In `client/src/test/java/com/sector0/client/uav/UavSignalAndHudTest.java`, add test `reconHudProjectsSpottedGroundVehiclesWithClassAndDistance`.

- [ ] **Step 2: Run tests to verify they fail**
  - Expected: FAIL.

- [ ] **Step 3: Implement server recon auto-spotting in `intel_plugin.rs` & `uav_plugin.rs`**
  - In `intel_plugin.rs`: add `pub fn record_recon_auto_spot(&mut self, spotter_team: u8, unit_id: u32, pos: DVec3, ttl_s: f32)` inserting/refreshing `spotted` entry for `spotter_team` with `remaining_s = remaining_s.max(ttl_s)` without modifying `player_cooldowns`.
  - In `uav_plugin.rs` (4 Hz cadence in `step_launchers_and_uavs`): for every live airborne non-grounded `rq20_puma` (`radius = (agl * 1.6).clamp(110.0, 190.0)`) and `mavic_3t` (`radius = (agl * 1.4).clamp(65.0, 120.0)`), scan `ctx.vehicles` within horizontal XZ radius underneath the drone; skip knocked-out vehicles, check smoke sphere intersection + voxel LOS (`count_occluding_voxels == 0`), and call `ctx.intel.record_recon_auto_spot(uav.team_id, v.id, v.chassis.pos + DVec3::Y * 1.2, 6.0)`.

- [ ] **Step 4: Render recon vehicle highlights in UAV HUD & 3D world overlay, and simplify RQ-20 map UI**
  - In `UavHudOverlay.java`: add pure-math projection helper + renderer called from both `renderMavicNadirHud` and `renderPumaIsrHud` that projects spotted ground vehicle `MapBlip`s (`unitKind 0..3`, `remainingS > 0`) from `worldState.latestTacticalMapSnapshot()` into screen coordinates using camera pose + FOV, drawing crisp amber/red tactical diamond + corner brackets + label (`TANK 240м` / `IFV 180м`).
  - In `ArtilleryWorldOverlayRenderer.java`: include spotted ground vehicle `MapBlip`s (`unitKind 0..3`, `remainingS > 0`) in `UavOverlayPlan` and draw crisp glowing 3D diamond/bounding highlight beacons above spotted vehicles in-world (visible while piloting recon drones AND on foot/in vehicles!).
  - In `UavMissionScreen.java`:
    - When `isRq20PumaSelected()`: plain `LMB` click on terrain immediately sets/moves `targetPos` (the recon orbit center); `Shift+LMB` optionally adds transit waypoints.
    - Simplify `renderBottomControlBar` for `RQ-20 Puma`:
      - Pre-launch: `−10м [Q]`, `+10м [E]`, `R=90м`, green `[Space] ЗАПУСТИТЬ RQ-20`, `[СБРОС]` (omitting redundant `РЕЖИМ: РАЗВЕД.` and red `[Shift] ЦЕЛЬ`).
      - In-flight: ONLY `[КАМЕРА (I)]`, `[ПЕРЕНЕСТИ ОРБИТУ]`, `[ДОМОЙ / RTH]` (zero dead altitude/radius/clear buttons!).
    - Update bottom hint line for RQ-20 to `"ЛКМ по карте — центр разведки · ПКМ — вращение · Колесо — масштаб"`.

- [ ] **Step 5: Run Rust & Java tests, clippy, fmt and commit**
  - Commit: `feat(uav-recon): auto-spot vehicles under recon drones with HUD/3D highlights and simplify RQ-20 map UI`

---

### Task 4: 1P Held Mavic, Drones & Drone Parts — Centroid Bounds Framing & 2-Point IK Hands

**Files:**
- Modify: `client/src/main/java/com/sector0/client/radio/EquipmentWorldRenderer.java:1010-1410, 2070-2130`
- Test: `client/src/test/java/com/sector0/client/uav/UavAssetAndPoseTest.java`

**Interfaces:**
- Produces: `EquipmentWorldRenderer.computeGeoModelBounds(GeoModelData)` (cached AABB + centroid); `EquipmentWorldRenderer.computeFirstPersonItemFraming(String itemId, GeoBounds)` + model-space 2-point IK hand anchoring for all 2H drones/controllers/launchers AND 1H drone parts/warheads (`pg7vl_warhead`, `og7v_warhead`, `fiber_spool_module`, `vog_17_drop`, `hedp_drop_mun`, `uav_battery`, `fpv_goggles`, `ew_jammer_portable`, `tactical_radio`).

- [ ] **Step 1: Write failing unit tests in `UavAssetAndPoseTest.java`**
  - Add test `firstPersonHeldDronesAndPartsStayInsideFrustumWithModelSpaceHandGrips`:
    - Load real `.geo.json` models for `mavic_3t`, `fpv_quad_10`, `rq20_puma`, `shahed_136`, `lancet_3`, `pg7vl_warhead`, `og7v_warhead`, `fiber_spool_module`, `vog_17_drop`, `hedp_drop_mun`.
    - Project all 8 transformed AABB corners of each held model through a standard 70° 16:9 1P camera (`near = 0.05`) and assert:
      - `minCameraZ <= -0.22f` (zero near-plane clipping!).
      - Visible center inside viewport (`|ndcX| <= 0.80f`, `ndcY >= -0.78f && ndcY <= 0.35f`) and lower bound not clipped past `-1.02f` for `mavic_3t`, `fpv_quad_10`, and all single-hand parts!
      - Left/right grip anchors (for 2H) and main-hand grip anchor (for 1H) lie directly on/within `0.06 m` of the transformed model surface (not floating in mid-air!).

- [ ] **Step 2: Run test to verify it fails**
  - Run: `client/gradlew.bat test --tests com.sector0.client.uav.UavAssetAndPoseTest --no-daemon`
  - Expected: FAIL (Mavic & parts exceed bottom frustum and hand anchors miss rotated models).

- [ ] **Step 3: Implement bounds centroid-centering, unclipped 1P framing & 2-point IK hand grips in `EquipmentWorldRenderer.java`**
  - Add `GeoBounds` record + static cache computing exact min/max/center/extents across all bone cubes in `GeoModelData` (in model meters `1/16`, respecting folded Mavic arm pose when `mavic_3t`).
  - Center every held 1P `.geo.json` model around its `GeoBounds` centroid before applying tuned `FirstPersonItemPose` (`baseX`, `baseY`, `baseZ`, `scale`, `yawDeg`, `pitchDeg`, `rollDeg`) so Mavic (`scale ~0.34f`, `baseY -0.22f`, `baseZ -0.72f`, slight hero pitch `18°`), FPV, Puma, Shahed, Lancet, controllers, and 1H parts (`pg7vl`, `og7v`, `fiber_spool`, `vog_17`, `hedp`, `uav_battery`) fit cleanly in view with zero clipping.
  - Replace hardcoded view-space `submitTwoHandedForearms` with **model-space 2-point arm IK** (reusing `submitFirstPersonMedicalArmBetween` vector math) connecting left/right shoulder origins to exact transformed left/right grip anchors on the rotated, scaled drone/controller/launcher!
  - Replace disconnected `submitSingleFirstPersonArm` on 1H drone parts/warheads/batteries/goggles with **2-point arm IK** gripping the actual model-space handle/body center of each part!

- [ ] **Step 4: Run Java tests & jar build and commit**
  - Run: `client/gradlew.bat test jar --no-daemon`
  - Commit: `fix(uav-1p): center held Mavic, drones, and parts in frustum with 2-point IK hand grips`

---

### Task 5: Realistic 2-Hand Grenade 1P Animation & Option-1 RMB Controls (`M67`, `F1`)

**Files:**
- Modify: `client/src/main/java/com/sector0/client/input/Sector0Keybinds.java:350-415, 488-530, 1120-1145, 2785-2860`
- Modify: `client/src/main/java/com/sector0/client/radio/EquipmentWorldRenderer.java:350-515, 1215-1295`
- Modify: `client/src/main/java/com/sector0/client/uav/UavHudOverlay.java:425-455`
- Create: `client/src/test/java/com/sector0/client/uav/GrenadeHandAnimationAndInputTest.java`

**Interfaces:**
- Consumes: `EquipmentWorldRenderer` 2-point arm IK helper from Task 4 (`submitFirstPersonMedicalArmBetween` / `submitFirstPersonArmBetween`); existing `ThrowGrenade` actions `0..4`.
- Produces: `EquipmentWorldRenderer.GrenadeAnimPhase` (`IDLE`, `PIN_PULLING`, `PIN_HELD`, `PIN_REINSERTING`, `THROW_WINDUP`, `THROW_FOLLOW_THROUGH`), `EquipmentWorldRenderer.computeGrenadePose(...)` (pure-math unit-testable pose for grenade body, detached `pin_ring` held in left hand, left/right IK wrists, smooth adrenaline tremor, over-right-shoulder throw arc), and Option-1 RMB grenade state machine in `Sector0Keybinds`.

- [ ] **Step 1: Write failing unit tests in `GrenadeHandAnimationAndInputTest.java`**
  - Test Option-1 input state machine:
    - Hold RMB -> sends `StartPinPull (0)` and transitions `IDLE -> PIN_PULLING -> PIN_HELD`.
    - Tap LMB while holding RMB (after pin pulled) -> sends `StartCook (1)`, pops `safety_spoon`.
    - Switch hotbar slot (or press `R`) while holding RMB & uncooked -> sends `CancelPin (4)`, enters `PIN_REINSERTING`, does NOT send throw.
    - Switch hotbar slot while cooked -> does NOT send `CancelPin`.
    - Release RMB -> enters `THROW_WINDUP` -> sends `ThrowHigh (2)` (or `ThrowUnderhand (3)` with Shift) at release apex `t >= 0.15 s` -> completes `THROW_FOLLOW_THROUGH` -> returns `IDLE`.
  - Test 2-hand procedural animation math (`computeGrenadePose`) for BOTH `m67_frag_grenade` and `f1_frag_grenade`:
    - During `PIN_PULLING` -> `PIN_HELD`, left wrist reaches `pin_ring`, pulls it away from `fuze_head`, and keeps holding `pin_ring` (`distance(leftWrist, pinRingPos) < 0.03 m`, `pin_ring` remains visible!).
    - Smooth non-zero multi-frequency tremor on both hands during `PIN_HELD` (bounded `<= 0.012 m`, zero discontinuities).
    - During `PIN_REINSERTING`, left hand smoothly returns `pin_ring` back to `fuze_head` (`distance -> 0`).
    - During `THROW_WINDUP`, right hand raises above right shoulder (`rightHandY > idleY + 0.18 m`, `rightHandX > idleX + 0.12 m`) while left hand tosses pin ring down-left; during `THROW_FOLLOW_THROUGH`, right hand whips forward through release arc.

- [ ] **Step 2: Run test to verify it fails**
  - Run: `client/gradlew.bat test --tests com.sector0.client.uav.GrenadeHandAnimationAndInputTest --no-daemon`
  - Expected: FAIL.

- [ ] **Step 3: Implement Option-1 RMB state machine in `Sector0Keybinds.java`**
  - Extract a clean testable controller helper (nested static or package-private) driving the Option-1 transitions:
    - RMB down rising -> `StartPinPull (0)` (`PIN_PULLING` `0.38 s` -> `PIN_HELD`).
    - LMB rising while RMB held & `!cooked` & elapsed >= `0.30 s` -> `StartCook (1)` (pops spoon).
    - Slot switch / `R` / screen open while holding RMB & `!cooked` -> `CancelPin (4)` + `PIN_REINSERTING` (`0.22 s`) before clearing.
    - RMB release -> `THROW_WINDUP` (`0.15 s`), firing `ThrowHigh (2)` (or `ThrowUnderhand (3)` if Shift held) at `0.15 s` using live player eye/look vector, then `THROW_FOLLOW_THROUGH` (`0.15 s`) before returning to `IDLE`.
  - Block vanilla attack & use while holding or animating a grenade (`m67_frag_grenade` / `f1_frag_grenade`).

- [ ] **Step 4: Implement realistic 2-hand animation in `EquipmentWorldRenderer.java` & HUD prompt in `UavHudOverlay.java`**
  - Render grenade body held in right hand (2-point IK) AND left arm (2-point IK) dynamically tracking `pin_ring` during `PIN_PULLING`, `PIN_HELD` (left hand holds extracted `pin_ring` visibly to the left-front with smooth adrenaline micro-tremor on both hands), `PIN_REINSERTING` (left hand inserts pin back into `fuze_head`), and `THROW_WINDUP` / `THROW_FOLLOW_THROUGH` (left hand drops/flicks `pin_ring` aside as brief debris while right arm winds up above right shoulder and whips forward-downward smoothly!).
  - Keep `pin_ring` visible (detached and carried in left hand!) until `THROW_WINDUP` tosses it away; keep `safety_spoon` hidden only once cooked/thrown.
  - Update grenade HUD hint in `UavHudOverlay.java` to reflect Option-1 controls (`ЧЕКА СНЯТА — ОТПУСТИ [ПКМ] ДЛЯ БРОСКА · [ЛКМ] СКОБА · [СМЕНА СЛОТА] ОТМЕНА`).

- [ ] **Step 5: Run Java tests & jar build and commit**
  - Commit: `feat(grenades): Option-1 RMB pin-pull/hold/reinsert/over-shoulder throw with 2-hand IK animation`

---

### Task 6: Physically Realistic UAV Sound Propagation & OpenAL EFX Occlusion

**Files:**
- Create: `client/src/main/java/com/sector0/client/audio/UavAcousticPhysics.java`
- Create: `client/src/main/java/com/sector0/client/mixin/ChannelMixin.java`
- Modify: `client/src/main/resources/sector0.mixins.json`
- Modify: `client/src/main/java/com/sector0/client/mixin/SoundEngineMixin.java:1-60`
- Modify: `client/src/main/java/com/sector0/client/audio/RetardedLoopSound.java:1-106`
- Modify: `client/src/main/java/com/sector0/client/audio/Sector0AudioEngine.java:90-105, 2170-2335, 2730-2770`
- Create: `client/src/test/java/com/sector0/client/audio/UavAcousticPhysicsTest.java`

**Interfaces:**
- Produces: `Sector0AudioEngine.LowPassFilterAccess` (`void sector0$setLowPass(float gainHf)`); `ChannelMixin` implementing `LowPassFilterAccess`; `RetardedLoopSound.lowPassGainHf()` + `updateTarget(x, y, z, volume, pitch, lowPassGainHf)`; `UavAcousticPhysics.computeSample(...)` (pure-math spherical `1/r` spreading + vanilla linear compensation + ISO-9613 atmospheric HF absorption + voxel occlusion attenuation/LPF + enclosed-cabin LPF + directivity + low-AGL ground boost + wind scintillation).

- [ ] **Step 1: Write failing unit tests in `UavAcousticPhysicsTest.java`**
  - Verify spherical `1/r` distance spreading (`gain(100 m) < 0.35 * gain(10 m)` — NOT 90% linear!), monotonic decay to `0.0` at `maxRange`, and vanilla-linear pre-compensated OpenAL volume strictly within `[0.0f, 1.0f]` across all `d in [0, maxRange]` for every UAV spec (`shahed_136`, `rq20_puma`, `lancet_3`, `fpv_quad_10`, `mavic_3t`).
  - Verify ISO-9613 atmospheric HF `lowPassGainHf` rolls off smoothly from `~1.0` near (`5 m`) to `0.14..0.24` at far range.
  - Verify solid block/terrain occlusion (`occludingBlocks >= 2`) drops BOTH volume (`<= 0.55x`) and `lowPassGainHf` (`<= 0.30f`), and enclosed armored cabin drops `lowPassGainHf` (`<= 0.38f`).
  - Verify multirotor downward directivity (louder below rotor plane than directly above), pusher fixed-wing aft/broadside directivity, and bounded organic wind scintillation (`d > 35 m`, zero NaN/negative values).

- [ ] **Step 2: Run test to verify it fails**
  - Run: `client/gradlew.bat test --tests com.sector0.client.audio.UavAcousticPhysicsTest --no-daemon`
  - Expected: FAIL.

- [ ] **Step 3: Implement `UavAcousticPhysics.java`, `ChannelMixin.java`, `RetardedLoopSound.java`, `SoundEngineMixin.java`, and wire into `Sector0AudioEngine.java`**
  - Create `UavAcousticPhysics.java` implementing `AcousticPropagationResult(float compensatedVolume, float lowPassGainHf, float directivityAndWindMult)` with per-UAV physical reference distances (`mavic_3t: 8m`, `fpv_quad_10: 12m`, `rq20_puma: 15m`, `lancet_3: 22m`, `shahed_136: 38m`), ISO-9613 HF absorption curve, voxel occlusion curve, enclosed cabin LPF, rotor/pusher directivity, low-AGL ground reflection warmth (`< 8 m`), and smooth multi-sine wind scintillation (`d > 35 m`).
  - Add `Sector0AudioEngine.LowPassFilterAccess { void sector0$setLowPass(float gainHf); }` and `ChannelMixin.java` (registered in `sector0.mixins.json`) applying OpenAL `ALC_EXT_EFX` `AL_FILTER_LOWPASS` (`AL_LOWPASS_GAINHF`) safely with graceful no-op and `destroy()` cleanup.
  - Extend `RetardedLoopSound` with smoothed `lowPassGainHf` (`0.08f..1.0f`) and `updateTarget(x, y, z, volume, pitch, lowPassGainHf)` (keeping existing 5-arg overload delegating with `1.0f`).
  - Extend `SoundEngineMixin` (`play` + `tickInGameSound`) to push `RetardedLoopSound.lowPassGainHf()` to `(LowPassFilterAccess) channel` on every active `RetardedLoopSound` channel.
  - In `Sector0AudioEngine.tickUavLoops`: sample 5 Hz cached solid-block occlusion count along segment from physical listener (`resolveListenerPosVec`) to retarded emission position `(sx, sy, sz)` using `client.level` DDA/step check (capped at 64 steps, cheap O(1)), pass into `UavAcousticPhysics.computeSample(...)`, and drive `volume`, `pitch`, and `lowPassGainHf` on all 5 UAV specs (`shahed_136`, `rq20_puma`, `lancet_3`, `fpv_quad_10`, `mavic_3t`).

- [ ] **Step 4: Run full Java test suite & jar build and commit**
  - Run: `client/gradlew.bat test jar --no-daemon`
  - Commit: `feat(uav-audio): physically realistic 1/r spreading, OpenAL EFX air absorption, voxel occlusion, directivity, and wind scintillation`
