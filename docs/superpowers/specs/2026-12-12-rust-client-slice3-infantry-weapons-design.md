# Sector-0 Native Rust Client — Slice 3: Infantry, Weapons, Stance/Parkour & Medical HUD Design & Plan

**Date:** 2026-12-12
**Branch:** `spike/rust-client` (worktree `.worktrees/spike-rust-client`)
**Baseline:** Commit `8a3e7a6` (Slice 2 Playable Vehicles verified live on RTX 5060 Ti Vulkan; `F5` + wheel/hotbar vehicle-exit leak fixed)
**Constraints:** Zero fork of `PfauLabs/mcrs` (`rev = 0a84dab`), reuse `sector0_weapons` & `sector0_medical` directly, strict pixel-art aesthetic (`FilterMode::Nearest`), `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic))]`.

---

## 1. Architecture & Technical Choices

### Approach A (Selected): Dedicated 1P Viewmodel HDR Pass + Unified `.geo.json` Weapon/Attachment Baker
- **Shared Simulation Crates:** Link `sector0_weapons` and `sector0_medical` directly into `sector0_client` — zero duplicated catalogs, recoil solvers, wall-obstruction math, stamina constants, or 7-zone Tarkov HP tables.
- **1P Weapon + Attachments + 2-Bone IK Hands (`render/viewmodel_pass.rs`, `shaders/viewmodel.wgsl`):**
  - Bake `assets/weapons/<id>/<id>.geo.json` and `assets/weapons/attachments/<id>/<id>.geo.json` at `32 u = 1 m` using `geo_mesh::bake_geo_model` (same `GeoVertex` & `mirror_x_quat` pipeline!).
  - Composite attachment models onto the weapon's bone pivots (`slot_optic`, `slot_muzzle`, `slot_underbarrel`, `slot_tactical`, `slot_mag`) and procedurally generate 2-segment pixel-art 1P arms (`upper_arm` + `forearm`) solved via analytic 2-bone IK from camera-space shoulders to `hand_right_ik` / `hand_left_ik`.
  - Render in `Core3dSystems::MainPass` `.after(vfx_pass).before(run_post_chain)` onto `Sector0HdrTarget` (with a dedicated viewmodel reverse-Z depth clear so the 1P weapon NEVER clips into walls while still receiving voxel/sun lighting, HDR muzzle flash bloom, NVG/FLIR, medical/concussion FX, and ACES tonemapping, and falls back to `ViewTarget` when preset is `OFF`).
- **3D Ocular Optics & World FOV Zoom:**
  - During ADS (`ads_progress_01`), interpolate `PlayerCamera` vertical FOV by `ads_fov_mult` (e.g. `0.85` for 1x collimator, `0.30` for 4x ACOG, `0.16` for 8x PM-II) and drive `Sector0RenderConfig.scope_dof_strength` for peripheral vignette/DoF in `post_final.wgsl` — **never** a fullscreen black vehicle aperture for infantry firearms.
  - Render crisp pixel reticle overlay centered on the optical axis when ADS with an equipped optic (collimator dot/ring or BDC reticle scaled to the ocular radius).
- **Tactical Flashlight & Laser Integration:**
  - When `TacticalMode` is `Flashlight` / `FlashlightLaser` / `IrFlood`, emit a real spotlight into `Sector0DynamicLights` (range `28 m`, `24°` half-angle, intensity `2.4`, `exclude_caster_id = LOCAL_PLAYER_CASTER_ID`) so infantry flashlights automatically cast real dynamic hardware shadows via our Slice 1 Shadow Atlas!
- **Strictly Diegetic Infantry HUD (matching Sector-0 design):**
  - **No** persistent numeric ammo counter, **no** hitmarker UI, **no** stamina bar.
  - Render in `render/hud_2d.rs`:
    1. **Top-left 7-zone Tarkov Medical Diagram** (shown ONLY when injured, bleeding, fractured, dressed, downed, or dead) with zone colors (`Head`, `Thorax`, `Stomach`, `RArm`, `LArm`, `RLeg`, `LLeg`), bleed/fracture outlines, speed multiplier, and center `DOWNED — BLEEDOUT` banner.
    2. **Transient 2.2s diegetic toast** at bottom-center for mag-check verbal fullness (`FULL`, `> HALF`, `HALF`, `< HALF`, `LOW`, `EMPTY`), fire-mode toggle (`SEMI` / `AUTO`), tactical mode, NVG toggle, and fire reject reasons.
    3. **`[ MOUNT ]` chip** when mounted & ADS (`ads > 0.5`).
    4. **Optical reticle** during infantry ADS with collimator/magnified optic.

---

## 2. Module Plan (Steps 4–8)

1. **Step 4 — `infantry/state.rs` & `infantry/stance_parkour.rs` + `protocol_bridge.rs`:**
   - Extend `Sector0ClientWorldState` to decode & store: `WeaponStateSync`, `WeaponHitFeedback`, `PlayerWeaponVisualSync` (other players), `PlayerStanceSync`, `PlayerStaminaSync`, `PlayerBodyAnimSync`, `MedicalState`, `MedicalDetailedState`, `GrenadeEvent`, `PlayerCombatFlinch`.
   - Implement `InfantryControlState` (stance `Stand`/`Crouch`/`Prone` via `Z` / `LShift` with eye-height camera lowering, `ParkourController` `VAULT_1B` / `MANTLE_1B` / `CLIMB_2B` on `Space + W`, combat roll on `CapsLock`, hold-breath on `LCtrl`, grenade throw state machine, medical FX bridge updating `Sector0RenderConfig.medical_desat` & `concussion_strength`, and `PlayerMovementEventMsg` / `PlayerStanceRequestMsg` sending).
2. **Step 5 — `infantry/weapon.rs`:**
   - Load `sector0_weapons::WeaponCatalog` (`assets/weapons/weapons_catalog.json`) + per-weapon `.sector0.json` IK/eye/slot anchors.
   - Implement weapon controls when NOT seated in a vehicle: `LMB` fire (`WeaponFireRequestMsg` with RPM gating, obstruction check via `sector0_weapons::compute_obstruction_01`, recoil impulse), `RMB` hold ADS, `R` reload, `H` fire mode, `U` tactical mode, `K` infantry NVG, `J` mag check, `Y` inspect, `V` melee bash, `WeaponObstructionSyncMsg` at 10 Hz.
   - Implement 3-layer procedural weapon physics (`RecoilSolverState` + spring kick + Lissajous breathing + hold-breath damping + mouse sway lag + reload/inspect/sprint animation curves) and camera recoil kick + ADS FOV zoom in `infantry/camera.rs`.
   - Inject active infantry tactical flashlight spotlight into `Sector0DynamicLights` and bullet impacts/tracers into `Sector0VfxPool` & `Sector0DecalStore`.
3. **Step 6 — `render/viewmodel_pass.rs` & `shaders/viewmodel.wgsl`:**
   - Dedicated 1P weapon + equipped attachments + 2-bone IK forearms/hands HDR viewmodel pass (depth-isolated, `FilterMode::Nearest`, HDR muzzle flash glow, `OFF` preset fallback) + 3P equipped-weapon rendering for remote players from `PlayerWeaponVisualSync` in `geo_gbuffer`.
4. **Step 7 — `render/hud_2d.rs` (Infantry/Medical/Optic HUD), `audio.rs` (Infantry Weapon/Medical/Parkour/Grenade Audio), `qa_bridge.rs`:**
   - Add 7-zone Tarkov medical diagram, downed bleedout banner, diegetic weapon toast, `[ MOUNT ]` chip, and infantry ADS collimator/scope reticle to `hud_2d.rs`.
   - Wire `kira` infantry audio: per-weapon 1P/3P/suppressed gunshots (`ak12`, `m4a1`, `awm`, `svds`, `glock17`, `deagle`), reload/mag/dry-fire/selector/tactical/NVG foley, bullet impacts/ricochets/cracks, grenade pin/bounce/frag blast, parkour/prone/roll sounds, and medical pain/heartbeat/breathing cues.
   - Add Slice 3 QA ops (`set_weapon_preview`, `infantry_action` for ADS/fire/reload/tactical/nvg/stance/mag_check, `set_medical_preview`, `test_f5_wheel_guard`) + state telemetry (`active_weapon_id`, `ads_progress`, `stance`, `tactical_mode`, `mcrs_camera_mode`, `hotbar_slot`, `medical_injured`).
5. **Step 8 — Independent Code Review, Quality Gate & Live Vulkan Verification:**
   - `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test -p sector0_client`.
   - Independent subagent review of Slice 3 + fix findings.
   - Live offscreen Vulkan suite against `sector0_server.exe` verifying:
     1. `F5` + `MouseWheel` guard inside & outside Abrams (zero leak on exit, normal control on foot!),
     2. 1P `ak12_2023` + attachments + 2-bone IK hands in hipfire + tactical flashlight dynamic beam/shadow,
     3. 1P ADS with magnified optic (`optic_acog_ta31` / `optic_1p87`) + FOV zoom + scope reticle + diegetic toast,
     4. Stance change (`Prone` camera lowering) + firing VFX/recoil + 7-zone Tarkov Medical HUD overlay,
     5. Zero `wgpu` validation errors!
