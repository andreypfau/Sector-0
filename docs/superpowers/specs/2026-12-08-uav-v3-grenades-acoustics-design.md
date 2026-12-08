# UAV Overhaul v3, 2-Hand Grenades & Physical UAV Acoustics — Design Spec

**Date:** 2026-12-08
**Branch:** `feat/uav-v3-grenades-acoustics` (from `main` `4144ec2`)
**Status:** Approved by user

## 1. Intent & Goals
Address 9 playtest issues discovered after UAV Overhaul v2:
1. **Zero 2–4.7 s server tick freezes & flight micro-teleports** on high-altitude FPV and Shahed flights.
2. **100% reliable FPV ground/vehicle detonation & Mavic tank drop impact** (eliminating silent duds and workbench prep desyncs).
3. **X-Ray Hitcam on ALL drone & drone-dropped ordnance vehicle hits** (direct, OBB fallback, manual FPV detonation, timed dropped grenades, close-proximity blasts).
4. **Real-time launcher reload/deploy countdown** in both `UavLauncherControlScreen` and the floating tank-style callout cloud.
5. **Recon drone auto-spotting & vehicle highlighting underneath** (`rq20_puma`, `mavic_3t`) across UAV camera HUD, 3D world overlay, and tactical map.
6. **Simplified RQ-20 Puma mission map screen** (LMB directly places/moves orbit center; 4 pre-launch controls; 3 in-flight controls; zero dead/strike buttons).
7. **Unclipped 1P held Mavic, drones & drone parts** with centroid bounds framing and 2-point arm IK grips.
8. **Realistic 2-hand grenade 1P animation & Option-1 RMB controls** for all grenades (`m67_frag_grenade`, `f1_frag_grenade`): hold RMB pulls & holds pin in left hand with subtle smooth tremor; LMB while holding RMB pops safety spoon (cooks); slot switch / cancel smoothly reinserts pin and stows; releasing RMB tosses pin aside and throws from above right shoulder.
9. **Physically realistic UAV sound propagation** (true `1/r` spherical spreading + OpenAL EFX `AL_LOWPASS_GAINHF` atmospheric HF absorption + 3D block/terrain wall occlusion + enclosed-cabin LPF + directivity + distant atmospheric wind scintillation, anchored to the operator's physical body with 343 m/s retarded emission & Doppler).

## 2. Approaches Considered
- **Chosen Approach (Native Engine Extension, Zero Wire Breaking Changes):** Extend existing subsystems in place (`Cargo.toml` dev dependency optimization, `UavChunkTicketTracker`, `ClientWorldState.UavClientEntity`, `uav_plugin.rs`, `intel_plugin.rs`, `EquipmentWorldRenderer`, `UavMissionScreen`, `UavHudOverlay`, `ArtilleryWorldOverlayRenderer`, `Sector0AudioEngine`, `RetardedLoopSound`, `ChannelMixin`/`SoundEngineMixin`). Reuses existing protocol messages (`UavLauncherStateMsg`, `TacticalMapSnapshot`, `XRayHitMsg`, `ThrowGrenadeMsg`, `UavCommandMsg`) with zero schema churn.
- **Rejected Alternatives:**
  - *Separate audio synth thread / custom mixer for drones:* duplicates OpenAL HRTF and breaks Minecraft volume sliders & drug audio integration.
  - *New protocol opcodes for launcher remaining seconds or recon blips:* unnecessary wire churn since `reload_progress` + spec duration and `TacticalMapSnapshot` `MapBlip` already carry the exact data needed.
  - *2D overlay/sprite fallback for 1P drones/parts/grenades:* fails visual realism; reusing `GeoModelData` bounds + 2-point arm IK matches `WeaponWorldRenderer` and `EquipmentWorldRenderer` medical poses.

## 3. Global Constraints
- **Zero wire-protocol breaking changes** (`sector0_protocol` codec & golden tests remain 100% backwards-compatible).
- **ChannelMixin / LowPassFilterAccess parity:** `Sector0AudioEngine.LowPassFilterAccess` exposes `void sector0$setLowPass(float gainHf);` and `ChannelMixin` implements it identically so merging concurrent medical audio work on `main` is conflict-free.
- **Creative Inventory & Lang parity:** No new item IDs added; existing `21` equipment items and UTF-8 no-BOM EN/RU lang files remain clean.
- **No blind `git add -A`** in main repo; keep untracked patch/crew-sound files untouched.
- **Verification floors:** Full `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `client/gradlew.bat test jar --no-daemon` must pass cleanly.

## 4. Per-System Behavioral Decisions
- **Server Performance (`Cargo.toml` + `uav_plugin.rs`):**
  - `[profile.dev.package."*"] opt-level = 2` (retaining `opt-level = 3` for `symphonia*` and adding `opt-level = 3` for `mcrs_minecraft_vanilla_worldgen`, `mcrs_minecraft_light_engine`, `mcrs_voxel`, `mcrs_minecraft_chunk`).
  - `UavChunkTicketTracker`: `1`-chunk movement hysteresis around a `3×3` loaded ring (adds new columns before releasing old ones, eliminating every-crossing single-column churn).
  - `UAV_CAMERA_STREAM_HYSTERESIS_CHUNKS = 3`, `UAV_CAMERA_STREAM_RADIUS = 7`.
  - Cap per-tick fiber drape raycasts (`MAX_FIBER_DRAPE_RAYS_PER_TICK = 6`) and cap `raycast_ground_surface_y` AGL telemetry probe to `220 m` (fallback `GROUND_SURFACE_Y`).
- **Client Flight Smoothing (`ClientWorldState.java` + `Sector0Network.java`):**
  - Capture `UavStateBatch` arrival timestamp on the client render thread (`apply` time).
  - `UavClientEntity`: extrapolate smoothly up to `160 ms` past `last.timelineNs()` using clamped velocity when packets stall; remove `250 ms` ring-wipe (use adaptive slew up to `1.5 s` before resetting) and preserve `server_tick` spacing instead of `1 ms` burst squashing.
  - Clear `Sector0ClientMod.clearLocalPreppedDroneConfig()` on ground placement / Puma hand-launch so client/server prep state stays synced.
- **Detonations & X-Ray (`uav_plugin.rs` + `UavCameraState.java` + `UavHudOverlay.java`):**
  - Ground fallback (`pos.y <= ground_y + 0.05`): armed FPV with payload ALWAYS detonates even if `step_events_fuel_exhausted` is true.
  - Dropped munitions (`vog_17_drop`, `hedp_drop_mun`, `m67`, `f1`): add vehicle OBB fallback (`sweep_uav_vehicle_obb_fallback`), and resolve vehicle damage + `XRayHit` for direct hits, OBB hits (re-aimed toward nearest plate/module center if uninflated ray misses), timed grenade detonations near vehicles, manual FPV detonations (`LMB`), and adjacent ground/voxel blasts within `blast_radius_m + 1.5 m`.
  - Populate non-zero overpressure parameters in `queue_ordnance_detonation` from ordnance spec (`overpressure_plate_max_mm`, `overpressure_reach_m`).
  - Hold FPV impact camera feed for `0.65 s` of blast static/flash on `UavDespawn.warheadDetonated()` before detaching back to operator body; display clear armed/unarmed payload status badge on FPV & Mavic HUD.
- **Real-Time Launcher Timer (`uav_plugin.rs` + `ClientWorldState.java` + `UavLauncherControlScreen.java` + `Sector0HudRenderer.java`):**
  - Server marks `l.dirty = true` every `4` ticks (`5 Hz`) while `deploy_remaining_s > 0.0 || reload_remaining_s > 0.0`.
  - Client `UavLauncherClientState.step(dt)` advances `reloadProgress` smoothly using `reloadTimeS` / `deployTimeS`, displaying live `%` and remaining seconds (`12.4 с`) in both the launcher deck screen and the floating callout cloud.
- **Recon Auto-Spotting & RQ-20 Map UI (`intel_plugin.rs`, `uav_plugin.rs`, `UavHudOverlay.java`, `ArtilleryWorldOverlayRenderer.java`, `UavMissionScreen.java`):**
  - Server auto-spots living target vehicles underneath airborne `rq20_puma` (`radius = clamp(agl * 1.6, 110, 190) m`) and `mavic_3t` (`radius = clamp(agl * 1.4, 65, 120) m`) at `4 Hz` with smoke + voxel LOS checks, refreshing `TacticalIntelState` (`TTL = 6.0 s`) without consuming manual spot cooldown.
  - Client renders tactical target brackets (`TANK`/`IFV`/`SPG`/`MLRS` + distance) in Mavic & Puma HUDs and 3D world highlight diamonds/boxes in `ArtilleryWorldOverlayRenderer`.
  - `UavMissionScreen` for `RQ-20 Puma`: plain `LMB` directly sets/moves orbit center (`Shift+LMB` optional waypoint); pre-launch has 4 controls (`-10м/+10м`, `R=90м`, `ЗАПУСТИТЬ RQ-20`, `СБРОС`); in-flight has 3 controls only (`КАМЕРА [I]`, `ПЕРЕНЕСТИ ОРБИТУ`, `ДОМОЙ [RTH]`).
- **1P Held Drones/Parts (`EquipmentWorldRenderer.java`):**
  - Compute cached model AABB bounds (`GeoBounds`) from `GeoModelData` and centroid-center all 1P drones, controllers, launchers, and single-hand parts/warheads so nothing clips the bottom/sides/near-plane.
  - Anchor left/right arms using model-space 2-point arm IK to actual grip anchors on the rotated, scaled model (both 2H drones/controllers and 1H parts).
- **2-Hand Grenades (`Sector0Keybinds.java`, `EquipmentWorldRenderer.java`, `UavHudOverlay.java`):**
  - Option 1 controls for both `m67_frag_grenade` and `f1_frag_grenade`:
    - Hold RMB: left hand reaches in, pulls `pin_ring`, and keeps holding the detached pin ring in the left hand while both hands exhibit smooth subtle multi-sine adrenaline tremor.
    - Tap LMB while holding RMB: pops `safety_spoon` (starts cooking, spawns spoon debris).
    - Slot switch / `R` while holding RMB & uncooked: plays smooth pin-reinsertion (`0.22 s`) and sends `CancelPin`.
    - Release RMB: left hand tosses pin aside (`0..0.09 s`), right arm winds up above right shoulder (`0..0.14 s`), releases throw packet (`ThrowHigh` / Shift=`ThrowUnderhand`) at `0.15 s`, and finishes follow-through (`0.28 s`).
- **Physical UAV Acoustics (`UavAcousticPhysics.java`, `RetardedLoopSound.java`, `Sector0AudioEngine.java`, `ChannelMixin.java`, `SoundEngineMixin.java`):**
  - True spherical `1/r` distance spreading (`d_ref / (d_ref + d)` with far-edge window & vanilla linear compensation so 3D OpenAL spatialization stays exact).
  - Per-source OpenAL EFX `AL_LOWPASS_GAINHF` combining ISO-9613 atmospheric HF absorption, 5 Hz cached 3D voxel/terrain occlusion raycast from operator body to retarded emission `p(t_e)`, and enclosed armored-cabin LPF.
  - Acoustic directivity (multirotor downward/rotor-plane bias; fixed-wing pusher aft/broadside bias), low-AGL ground reflection warmth (`< 8 m`), and organic atmospheric wind scintillation (`d > 35 m`).
