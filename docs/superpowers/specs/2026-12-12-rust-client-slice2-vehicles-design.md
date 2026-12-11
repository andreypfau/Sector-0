# Sector-0 Native Rust Client — Slice 2: Playable Vehicles Design & Plan

**Date:** 2026-12-12
**Branch:** `spike/rust-client` (worktree `.worktrees/spike-rust-client`)
**Baseline:** Commit `b0da1e4` (Slice 1 HDR/Shadows/Water/VFX/FLIR/NVG verified live on RTX 5060 Ti Vulkan)
**Approved Choices:** Option **A** (compact playable vehicle combat loop + ballistic reticle + tactical module/crew status; defer 3D X-Ray hitcam & 3D hologram) + Approach **1** (lightweight native `wgpu` 2D HUD & reticle overlay over `ViewTarget`), with in-vehicle seat switching without exiting (`[` / `]`).

---

## 1. Scope & Non-Goals

### In Scope (Slice 2)
1. **Vehicle Catalog & Full State Sync (`vehicle/state.rs`, `protocol_bridge.rs`):**
   - Load all `assets/vehicles/<id>/<id>.sector0.json` specs (`VehicleSpec`) once at startup (reusing `sector0_data::vehicle::parse_vehicle_spec`).
   - Expand `ClientVehicleRecord` to hold full `VehicleStateMsg` telemetry (speed, gear, RPM, wheel offsets, track distances, slip, reload progress, crew swap timer, flags, ammo slots/counts, MG mags, smoke/FPE charges, crew alive mask, module health, LRF distance & zero, steer angle, destroyed deco mask) + 8-snapshot jitter interpolation buffer (~85 ms behind live) + recoil & camera shake timers.
   - Track `SeatOccupancy` per vehicle and resolve local player occupancy via `mcrs_minecraft_client_world::joined_game::JoinedGame.player_id` (`u32`).
   - Track `TurretDetach` events with live `sector0_vehicle_physics::DetachedTurretState` stepping + resync from server.
   - Wire `VehicleHitDecal` into `Sector0DecalStore` (world-projected armor hit/ricochet mark on the vehicle's live hull transform).
2. **Boarding, In-Vehicle Seat Switching & 20 Hz Input (`vehicle/control.rs`):**
   - Exact Sector-0 keybinds matching `Sector0Keybinds.java`:
     - `E`: Enter nearest looked-at vehicle (OBB reach `<= 2.8 m`, look dot `>= 0.45`; `Shift+E` prefers `rcws_mg` else `driver_main`), or Exit when seated.
     - `[` / `]`: Direct in-vehicle seat switch (`SeatActionKind::SwitchSeat`) circularly across `spec.seats` without exiting.
     - `W/S/A/D`, `B` (brake), `LMB` (primary fire / HK commander slew), `Space` (coax/RCWS secondary fire), `1–4` (ammo slot), `RMB` / `LShift` (toggle 1P optics), `Z` + Mouse wheel (optic zoom / 3P orbit distance), `K` (sensor mode `NORMAL → NVG → FLIR_WHOT → FLIR_BHOT`), `F5` (3P back / 3P front / 1P cab), `V` (`LrfPingMsg`), `G` (`SmokeDeploy`), `6` (`FireExtinguisher`), `L` (headlights), `T` (stabilizer, default `true`), `R` (repair toggle), `H` (ESS), `C` (Hunter-Killer), `U` (IR spotlight), `Right Alt` (free-look).
   - Suppress vanilla `MovementInput` and `AttackInput` while seated so the player doesn't walk or punch blocks inside the tank.
   - Sync `render::config::Sector0RenderConfig.optics` directly from active vehicle 1P sensor mode (`NORMAL`/`NVG`/`FLIR_WHOT`/`FLIR_BHOT`).
   - Send `VehicleInputMsg` at 20 Hz (`FixedUpdate`) with unshaken `aim_world` (boresight pivot in 1P gunner/RCWS; parallax-blended world/vehicle raycast in 3P; clamped commander view in CITV/HK).
3. **Vehicle Cameras, Zoom & Shake (`vehicle/camera.rs`):**
   - Zero-fork `PlayerCamera` override running in `PostUpdate` `.after(TransformSystems::Propagate).before(CameraUpdateSystems)` (recomputing `GlobalTransform`, `CameraOrigin`, and `Projection` FOV cleanly after `mcrs::camera::place_camera` with zero race).
   - Modes: `ThirdPersonBack` (exponentially damped orbit pivot, `[4.8..12.5] m` wheel-adjustable spring-arm with voxel wall pullback), `ThirdPersonFront`, `FirstPersonOptics` (gunner/RCWS boresight-coupled with `baseFov / zoom`, `±18° / ±12°` lead cursor tracking, recoil kick), `CommanderCitv` (360° yaw, `[-60°..+15°]` pitch), `FirstPersonCab` (clamped relative yaw/pitch with hull roll projection).
   - Procedural camera shake from cannon fire (`ProjectileSpawn`), nearby blasts (`BlastWaveEvent`), and non-pen impacts (`VehicleCueKind::ConcussionNonPen`).
4. **Live Bone Animation & Detached Turrets (`geo_mesh.rs`, `render/geo_gbuffer.rs`):**
   - Extend `VehicleBoneRoles` + `evaluate_bone_matrices` for:
     - Tracked roadwheel vertical `offset_y` (`left/right_wheel_offsets`), roadwheel/idler/sprocket X spin (`-track_distance / radius`), belt bone hide when dynamic,
     - Wheeled axle `offset_y`, steerable Y yaw (`steer_angle_rad`) before X spin, steering wheel Z spin,
     - Main cannon & RCWS recoil Z-slide (`evaluate_recoil_curve`),
     - Hiding `turret_yaw_bone` subtree when `FLAG_TURRET_DETACHED` is set, and rendering detached turret instances at their `DetachedTurretState` world pose with charred tint.
5. **Native `wgpu` 2D Vehicle HUD & Ballistic Reticle (`render/hud_2d.rs`, `shaders/hud_2d.wgsl`, `vehicle/reticle.rs`):**
   - Single instanced/batched alpha-blended `wgpu` quad pipeline rendered onto `ViewTarget` `.after(post_chain).before(draw_gui)` (1 draw call for all colored bars, lines, circles, arcs, and crisp 5×7 bitmap text glyphs packed in a small R8 texture atlas — zero external UI crate needed).
   - **Ballistic reticle math** (`vehicle/reticle.rs`): exact port of `BallisticReticleMath.java` (`ballistic_drop_meters`, `drop_pixels`, range ladder `400..2000 m`, LRF zeroed/unzeroed marker, 1P gunner lead cursor).
   - **HUD Layout (when seated):**
     - Top compass ribbon (120° tape, cardinal ticks, hull chevron, numeric heading).
     - 3P dual reticle (outer aim circle + lagging muzzle circle + radial reload arc) OR 1P circular optics aperture + nation reticle (Abrams green / Sosna-U red-orange / NATO white) + drop ladder + LRF range + zoom/sensor header + lead ring.
     - Bottom-left telemetry & crew/module box: `KM/H · GEAR · RPM`, active seat label + crew swap timer, compact module/crew health chips (`CREW`, `ENG`, `GUN`, `TRK`, `FIRE`/`REPAIR`).
     - Bottom-center weapon & status strip: ammo slots `1..4` (active/queued highlight, count, reload fill), `[G]` smoke, `[6]` FPE, status chips (`T STAB`, `L LIGHT`, `H ESS`, `C HK`, `V LRF`).
6. **Vehicle Audio (`audio.rs`):**
   - Extend `Sector0AudioPlugin` with spatial/distance-scaled one-shots (`cannon_120mm_int/ext`, `howitzer_155`, `mg_coax`, `mg_crows`, `reload_lock/autoloader`, `lrf_ping`, `hatch_clank`, `impact_pen/ricochet/nonpen`, `smoke_launch`, `barrel_thud`, `track_snap`, `era_detonate`, `cookoff_pop`, `concussion_ring`) + managed looping tracks for the local/nearest vehicle (engine idle/high turbine/diesel pitch+gain from RPM, tracks/tires roll from speed/slip, turret traverse hysteresis loop).
7. **QA Bridge & End-to-End GPU Verification (`qa_bridge.rs`):**
   - Add QA ops: `enter_vehicle` (`vehicle_id`, optional `seat_id`), `switch_seat` (`step` or `seat_id`), `exit_vehicle`, `vehicle_drive` (`throttle`, `steer`, `brake`, `fire_primary`, `fire_secondary`, `optics_1p`, `sensor`, `zoom_idx`, `lrf_ping`), and extend `state` response with `seated_vehicle_id`, `seated_seat_id`, `camera_mode`, `first_person_optics`, `zoom_factor`, `speed_kmh`, `gear`, `reload_progress`, `lrf_distance_m`.
   - Live Vulkan verification: board Abrams via QA/protocol, switch seats without exiting, drive forward (confirm position delta + animated wheels), toggle 1P Gunner Optics + FLIR + Zoom + LRF ping + fire main cannon (confirm ballistic reticle HUD, recoil, blast VFX, sound trigger, and 0 `wgpu` errors).

### Explicit Non-Goals (Deferred)
- 3D X-Ray hitcam (`XRayHit` PiP) and 3D rotating hologram (`VehicleHologramRenderer`).
- Artillery/SPG indirect fire map, outrigger/spade deployment UI, MLRS quadrant screen.
- Infantry weapons / 1P hands / parkour (Slice 3).

---

## 2. Implementation Sequence (Steps 3–8)

1. **Step 3 — `vehicle/state.rs` & `vehicle/control.rs` + `protocol_bridge.rs`:**
   - Add `sector0_vehicle_physics` dependency to `sector0_client/Cargo.toml`.
   - Expand `ClientVehicleRecord` + snapshot ring buffer + `VehicleSpecCatalog` + `SeatOccupancy` + `DetachedTurretState` tracking.
   - Implement `VehicleControlState`, boarding OBB target finder, `E` enter/exit, `[` / `]` in-vehicle seat switch, `1–4` ammo select, `VehicleInputMsg` 20 Hz sender, `MovementInput` suppression, and unit tests.
2. **Step 4 — `vehicle/camera.rs`:**
   - Zero-fork `PlayerCamera` override (3P back/front with voxel pullback, 1P gunner/RCWS boresight + FOV zoom + lead tracking, commander CITV, 1P cab, procedural camera shake) + unit tests.
3. **Step 5 — `geo_mesh.rs` & `render/geo_gbuffer.rs`:**
   - Tracked/wheeled wheel offsets & spin, steering angle, cannon/RCWS recoil curve, detached turret hiding & detached turret mesh rendering, `VehicleHitDecal` projection + unit tests.
4. **Step 6 — `vehicle/reticle.rs`, `render/hud_2d.rs`, `shaders/hud_2d.wgsl`:**
   - Ballistic drop & lead projection math + unit tests.
   - Native `wgpu` 2D batched quad + 5×7 bitmap glyph atlas renderer (compass, dual 3P reticle, 1P circular optics reticle + drop ladder + LRF, telemetry, crew/module chips, ammo & status bar).
5. **Step 7 — `audio.rs` & `qa_bridge.rs`:**
   - Full vehicle one-shot cues + looping engine/tracks/traverse mixer in `kira` + QA bridge seat/drive/optics/fire ops.
6. **Step 8 — Independent Review, Quality Gate & Live Vulkan Verification:**
   - `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test -p sector0_client`.
   - Independent subagent code review on Slice 2 changes + fix any findings.
   - Live offscreen Vulkan test against `sector0_server.exe` capturing screenshots of:
     1. 3P Seated Tank Driving + Dual Reticle + Full HUD,
     2. Seat Switch (`[`/`]`) in-vehicle without exiting,
     3. 1P Gunner Optics + Ballistic Drop Ladder + Zoom + LRF,
     4. 1P Gunner Optics + FLIR White-Hot + Cannon Fire (recoil + blast VFX + reticle).
