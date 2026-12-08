# UAV Overhaul v2 — Design Specification

**Date:** 2026-12-08  
**Branch:** `feat/uav-overhaul-v2` (isolated worktree from `main` @ `25c5b76`)  
**Status:** Approved (User selected Option 1)

---

## 1. Intent & Scope

Overhaul Sector-0's UAV gameplay, physics, rendering, performance, and explosion feedback based on playtest feedback and reverse-engineering of the user's reference mod (`FPVtoMinecraft-1.20.1-V1.1.4.jar`):

1. **Smooth FPV (`FPVtoMinecraft` feel) & Smooth DJI Mavic Controls:** Replace twitchy 20 Hz binary impulse controls and instantaneous `±77°` tilt snaps with render-frame `128 Hz` client prediction, Betaflight `bfRate` (`rcRate=1.15, superRate=0.67, expo=0.0`) + `40 ms` 1st-order angular inertia LPF, Mode-2 Acro default (`W/S` sticky throttle `0.4/s`, `A/D` smooth spring-centered yaw `2.0/s` ramp / `3.5/s` decay, Mouse X/Y = Roll/Pitch), `TAB` toggle to smooth Stabilized mode, and separate DJI Cine/Hover controls for Mavic 3T with zoom-scaled local yaw + gimbal pitch.
2. **Ground Placement → Connect → Disconnect Persistence → Server Chunk Loading:** Placing `fpv_quad_10` or `mavic_3t` puts the drone physically on the ground in `GroundedIdle` without forcing camera lock. Connecting (`V` / right-click with controller/goggles/tablet) enters live control; disconnecting (`I`/`Esc`) leaves the drone in the world (parked on ground or hovering in place, including FPV quads). Every active UAV holds a ref-counted `mcrs` `ColumnLoading` chunk ticket so server terrain/vehicles stay loaded around the drone independently of the operator's body.
3. **Eliminate UAV Control Stuttering/Lag:** Tick-anchor `UavClientEntity` snapshots (`server_tick * 50ms + clockOffsetNs`) + quaternion `slerp`; stop 20 Hz unconditional `StrategicCameraView` re-inserts and add 2-chunk hysteresis; eliminate 600 m per-tick fiber/LOS raycast storms (skip LOS on fiber, 4 Hz LOS cache on RF, ground-flag fiber nodes with `64 m` max ray); disable stacked `cinema_*` post-processing while `uav_signal` is active; cache `FiberFilamentRenderer` drape/light on sync; guard idle `RadioOpenAlMixer` JNI calls.
4. **Reliable First-Hit Impact Detonation:** Lower FPV `arming_min_dist_m` from `15.0` to `2.5` m and `impact_detonate_min_speed_mps` floor from `4.0` to `2.0` m/s; replace zero-width voxel ray with inflated multi-probe airframe sweep (`0.35 m` quad, `0.65 m` fixed-wing); add swept inflated vehicle AABB/OBB fallback alongside armor plate trace; fix `UAV_CMD_ABORT_SELF_DESTRUCT` and `AirburstWarhead` shoot-down to inspect `uav.payload_id`.
5. **Standalone `shahed_136` & `lancet_3` Items + Empty Launchers + Look-At Tank-Style Callout:** Add standalone `shahed_136` and `lancet_3` equipment items (Creative Inventory Contract compliant: 32×32 pixel-art icons, item/model JSONs, EN/RU lang, parity test). Field-placed launchers spawn **empty** (`LAUNCHER_STATE_EMPTY`), load from player's `shahed_136`/`lancet_3` item, and pack up whether empty or loaded. `UavLauncherControlScreen` opens **only** when looking directly at the launcher (raycast + occlusion), accompanied by a tank-style floating prompt cloud via `Sector0HudRenderer.renderVehicleCallout(...)`.
6. **Fast Steep Terminal Dive:** Remove `min_standoff >= 145 m` flat outward breakaway loop in `step_dive_pn_kinematics`; enter banked descending dive immediately toward target.
7. **Usable RQ-20 Puma Mission & Tablet Control:** Plan RQ-20 waypoints/orbit/altitude in `UavMissionScreen` (`uav_tablet`) and hand-launch along that route (`UavLaunchOrderMsg` with `launcher_id = 0`), make quick hand-launch climb directly toward a reachable `75 m` AGL / `90 m` orbit, and support live EO/FLIR camera viewing, in-flight retargeting, and RTH (`action = 3`).
8. **Mavic 3T Real Rear Slide-In Battery Bay:** Split `battery_tail`, `bat_latch_left/right`, `bat_led_bar`, `bat_pwr_btn` in `mavic_3t.geo.json` into a `"battery"` bone sliding along `+Z` (`normal = (0, 0, +1)`), removing the floating FPV LiPo above the orange RTK dome.
9. **Visible First-Person Hands Holding Drones & Controllers:** Fix `EquipmentWorldRenderer.submitTwoHandedForearms()` (which placed both arms at `ndcY <= -1.14`, completely off-screen) by anchoring visible left/right forearms directly to item-local grip coordinates inside the held item's `poseStack`.
10. **Mavic 3T OcuSync Digital Camera Feed & DJI Tactical HUD:** Add an always-on digital video-link baseline in `s0_uav_signal.fsh` Mode 2 (subtle sensor resolution quantization, 4:2:0 chroma/DCT micro-artifacts, light CMOS ISO grain, camera contrast) plus clean DJI Pilot 2 tactical framing (gimbal pitch ladder, speed/VS/ALT/DIST telemetry, zoom/sensor badges, clamped non-overlapping layout) and compact FPV stick overlay.
11. **Explosion Shake & First-Stage Mild Concussion Onset Tinnitus:** Enable Stage-1 seismic shock for `SOURCE_SHAHED_DETONATION`, boost nearby small-charge drone blast kick/tremor, propagate operator-nearby blast shake into active UAV camera views, and add a first-onset mild concussion band (`0.85..2.8 kPa`) triggering a subtle clean tinnitus ring when transitioning from zero concussion.

---

## 2. Approaches Considered

- **Approach 1 (Chosen): Hybrid Render-Frame Client Prediction + Authoritative Server Physics & `ColumnLoading` Tickets**
  - Mirrors `FPVtoMinecraft`'s smooth feel (128 Hz render-frame sub-stepping, `bfRate` + 40 ms LPF, Mode-2 Acro default + `TAB` Stabilized, smooth DJI Mavic mode) while preserving Sector-0's server-authoritative combat/anti-cheat model (server runs matching `bfRate`/LPF kinematics + holds `ColumnLoading` chunk tickets + tick-anchored reconciliation).
- **Approach 2 (Rejected): Pure Client-Authoritative Player-Entity Hijack (`LocalPlayer` IS the drone)**
  - Would conflict with Sector-0's custom `mcrs` server engine, multi-drone switching, seated vehicle crew, medical hitboxes, and existing `UavRegistry` anti-cheat architecture.

---

## 3. Global Constraints

- **Creative Inventory Contract (`AGENTS.md`):** New items `shahed_136` and `lancet_3` MUST have `items/*.json`, `models/item/*.json`, `textures/item/*.png` (32×32 pixel-art), `en_us.json` + `ru_ru.json` (UTF-8 without BOM), `EquipmentAssetRegistry.CREATIVE_EQUIPMENT_ITEM_IDS`, and passing `CreativeInventoryParityTest`.
- **Protocol Parity:** Every Rust `sector0_protocol` change MUST be mirrored 1:1 in `client/src/main/java/com/sector0/client/net/Sector0Protocol.java` with roundtrip unit tests on both sides.
- **No Unrelated Edits:** Preserve all `25c5b76` medical/UI work and never touch weapons files or untracked crew audio.
- **Verification Floor:** `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `.\gradlew.bat test jar --no-daemon` must all pass with 0 failures and 0 warnings.
