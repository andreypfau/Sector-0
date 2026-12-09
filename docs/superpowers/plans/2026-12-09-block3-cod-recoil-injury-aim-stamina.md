# Block 3 Implementation Plan — CoD-Style Gunplay, 5-Channel Injury/Physiology Aim & Diegetic Dual Stamina

**Spec Reference:** [2026-12-09-weapons-animations-immersion-overhaul-design.md](../specs/2026-12-09-weapons-animations-immersion-overhaul-design.md) (§5, §1.5 `0x38`)  
**Branch Target:** `feat/weapons-overhaul-block3` (branched from approved `feat/weapons-overhaul-block2`, NEVER merged to `main` until user approval).

---

## Core Non-Negotiable Constraints
1. **ZERO HUD stamina bars, numbers, or text** (strictly diegetic — felt through jump height, landing heaviness, sprint cancel, heavy breathing, sway/tremor, ADS drop, and breath-hold break).
2. **Creative & Spectator exempt:** `is_invulnerable_gamemode(gm)` (matching `medical_plugin.rs`) disables stamina drain, jump fatigue, roll/bash/ADS stamina gating, and movement slowdowns in Creative & Spectator; active in Survival & Adventure.
3. **Pure Rust crate hygiene:** `crates/sector0_weapons/src/stamina.rs` has ZERO `bevy`, `tokio`, or `mcrs_*` dependencies, zero `unwrap()`/`expect()`/`panic!()` outside tests, and full NaN/Inf guards.
4. **Lockstep protocol parity:** `0x38 PlayerStaminaSyncMsg` (S→C) matches byte-for-byte with cross-language golden hex vectors in both Rust (`wire_roundtrip.rs`) and Java (`Sector0CodecTest.java`); `0x3A` remains unallocated until Block 4.
5. **Non-fullscreen 3D optics (Approach A) preserved:** CoD FOV punch (`+0.8..1.4°`) and shock roll apply cleanly without breaking 3D ocular lens projection or eye-relief shadow.

---

## Task Breakdown (TDD-First, Atomic Commits)

### Task 1: Pure Rust Diegetic Dual Stamina & Jump-Series Fatigue (`sector0_weapons::stamina`) + Protocol `0x38`
- **Files:**
  - `crates/sector0_weapons/src/stamina.rs` (new) + `crates/sector0_weapons/src/lib.rs`
  - `crates/sector0_weapons/tests/stamina_and_fatigue.rs` (new)
  - `crates/sector0_protocol/src/{messages,codec}.rs` + `crates/sector0_protocol/tests/wire_roundtrip.rs`
  - `client/src/main/java/com/sector0/client/protocol/Sector0{Messages,Codec}.java` + `Sector0CodecTest.java`
  - `client/src/main/java/com/sector0/client/state/ClientWorldState.java` + `Sector0ClientMod.java`
- **Design (`PlayerStaminaState`):**
  - `leg_stamina: f32` (`0..100`), `arm_stamina: f32` (`0..100`), `jump_fatigue_stack: f32` (`0..3.0`), `jump_cooldown_s: f32`, `landing_slow_remaining_s: f32`, `landing_slow_mult: f32`, `leg_exhausted: bool` (`< 12.0` enter, `>= 28.0` clear), `arm_exhausted: bool` (`< 10.0` enter, `>= 26.0` clear), `total_gear_kg: f32` (hook ready for Block 5 encumbrance, default weapon+loadout mass).
  - Exact jump-series degradation tiers:
    - Fresh (`stack < 0.6 && leg >= 45`): `height_mult = 1.00`, `horiz_mult = 1.00`, `land_slow = 0.12 s @ 0.88x`, `cooldown = 0.20 s`.
    - 2nd jump (`0.6..1.5`): `height_mult = 0.86`, `horiz_mult = 0.82`, `land_slow = 0.24 s @ 0.72x`, `cooldown = 0.38 s`.
    - 3rd+ jump (`>= 1.5 || leg < 35`): `height_mult = 0.72`, `horiz_mult = 0.65`, `land_slow = 0.42 s @ 0.55x`, `cooldown = 0.65 s`.
    - Exhausted (`leg_exhausted || leg < 18`): jump blocked (`can_jump = false`), sprint dropped to walk.
  - `arm_stamina`: ADS drain (`5.5..9.5/s` by ergo/weight, `× 0.65` crouch, `× 0.20` prone, `0.0` mounted; `× 1.6..2.2` with arm injury/fracture), `LCtrl` hold-breath (`-16.0/s`), `melee_bash` (`-16.0`); regen `+22.0/s` when not ADS or mounted.
  - `leg_stamina`: jump (`-24 × (1 + 0.25 * stack)`), roll (`-26.0`), tac-sprint (`-16.0/s`), sprint (`-7.5/s`); regen `+16/s` standing, `+21/s` crouch/prone, `+8/s` walk; scaled by hydration/energy/bleeding, `+55%` under adrenaline/energy drink.
  - **Wire Packet `0x38 PlayerStaminaSyncMsg` (S→C, owner-only, 10 bytes payload):**
    - `leg_stamina_q: u8` (`0..255`), `arm_stamina_q: u8` (`0..255`), `jump_fatigue_q: u8` (`0..255` = `0.0..3.0`), `landing_slow_ms: u16`, `jump_cooldown_ms: u16`, `stamina_flags: u8` (`bit0 = leg_exhausted`, `bit1 = arm_exhausted`, `bit2 = active_survival_mode`, `bit3 = exertion_heavy`), `gear_weight_hg: u16` (hectograms `0.1 kg` units, ready for Block 5).

### Task 2: Server-Authoritative Stamina Integration (`weapon_plugin.rs` + `medical_plugin.rs`)
- **Files:**
  - `crates/sector0_server/src/weapon_plugin.rs`
  - `crates/sector0_server/src/medical_plugin.rs`
  - `crates/sector0_server/src/vehicle_plugin.rs` (if needed)
- **Behavior:**
  - Add `PlayerStaminaComponent(pub PlayerStaminaState)` component attached on player spawn.
  - In `tick_weapon_runtimes` (20 Hz): if `is_invulnerable_gamemode(gm)`, reset stamina to full `100/100` (`active_survival_mode = false`) and skip penalties; else tick `PlayerStaminaState::step(...)` using live stance, sprint/tac-sprint, ADS, hold-breath, mount, weapon mass/ergo, and `PlayerMedical` (`energy`, `hydration`, `bleeding`, `adrenaline_s`, `left/right_arm_impaired`).
  - Handle `MOVEMENT_EVENT_JUMP` (`0x36` event 1): deduct jump `leg_stamina`, increment `jump_fatigue_stack`, start `jump_cooldown_s` & `landing_slow`.
  - Gate `MOVEMENT_EVENT_ROLL` on `leg_stamina >= 26.0 && !leg_exhausted` (in Survival/Adventure) and deduct `26.0`.
  - Gate `MOVEMENT_EVENT_MELEE_BASH` on `!arm_exhausted && arm_stamina >= 16.0` (in Survival/Adventure) and deduct `16.0`.
  - Send `0x38 PlayerStaminaSync` to owner on state change or 5 Hz heartbeat while draining/recovering.
  - Integrate `landing_slow_mult` and `leg_exhausted` sprint-cap cleanly into `medical_plugin::compute_impaired_max_horiz_step_m`.

### Task 3: CoD MW Punchy 3-Layer Recoil + FOV Punch + Shock Roll (`recoil.rs`, `WeaponProceduralPhysics.java`, `CameraMixin.java`)
- **Files:**
  - `crates/sector0_weapons/src/recoil.rs` + `crates/sector0_weapons/tests/stance_and_recoil.rs`
  - `client/src/main/java/com/sector0/client/weapon/WeaponProceduralPhysics.java`
  - `client/src/main/java/com/sector0/client/weapon/WeaponWorldRenderer.java`
  - `client/src/main/java/com/sector0/client/mixin/CameraMixin.java`
  - `client/src/test/java/com/sector0/client/weapon/WeaponProceduralPhysicsTest.java`
- **Behavior:**
  - Upgrade weapon spring damper from sluggish `ω_n = 22..29, ζ = 1.05` to crisp CoD MW **`ω_n = 36..42, ζ = 0.72`** (fast punchy shoulder recoil & dry recovery with crisp micro-overshoot).
  - Add independent muzzle flip around stock pivot, high-frequency `boltVibe` mechanical impulse, random micro-roll (`±1.6°`), short **CoD FOV punch `+0.8..1.4°`** (`0.03 s` hit → `0.11 s` decay, wired into `CameraMixin.calculateFov`), and shock camera roll (`±0.45°`, wired into `CameraMixin`!).
  - Adjust grip ergonomics & 1P left-hand wrist angle dynamically for `grip_rk1_vert`, `grip_afg2_angled`, and bare handguard.

### Task 4: 5 Independent Physiological Aim & Hand Channels + Client Diegetic Stamina Prediction (`WeaponProceduralPhysics`, `WeaponClientState`, `KeyboardInputMixin`, `Sector0Keybinds`, `LocalPlayerMixin`)
- **Files:**
  - `client/src/main/java/com/sector0/client/weapon/WeaponProceduralPhysics.java` (5-channel physiological solver)
  - `client/src/main/java/com/sector0/client/weapon/WeaponClientState.java` (local stamina prediction synced with `0x38`)
  - `client/src/main/java/com/sector0/client/input/Sector0Keybinds.java` (send `MOVEMENT_EVENT_JUMP`, enforce ADS/breath-hold drop on `arm_exhausted`, trigger exertion breathing SFX)
  - `client/src/main/java/com/sector0/client/mixin/KeyboardInputMixin.java` (diegetic jump block/cooldown, sprint cancel on `leg_exhausted`, landing slow curve)
  - `client/src/main/java/com/sector0/client/mixin/LivingEntityJumpMixin.java` (or `LocalPlayer` jump impulse scaling `1.00x -> 0.86x -> 0.72x` on vertical `dy` & horizontal sprint-jump boost — strictly bypassed in Creative/Spectator!)
- **5 Physiological Channels:**
  1. **Pain (`effectivePain01 > 0.12`):** 5–8 Hz irregular multi-harmonic tremor (X/Y/Roll) + sporadic sharp spasm jerks (`0.4–1.2°` every `2.5–5.5 s`) + up to `+35%` ADS slowdown.
  2. **Arm Injury / Fracture (`LeftArm`/`RightArm` HP < 50%, Fracture, or Blacked):** persistent heavy cant/roll (`-2.5°..-5.5°`) & sag toward injured arm, `1.6–2.4×` mouse turn lag, `50–80%` shorter hold-breath, compensated `65%` when `Mounted` or `Prone`.
  3. **Exertion / Low Stamina (`leg < 40%` / `arm < 40%` / low energy):** deep rhythmic vertical breathing heave tied to leg stamina + shaking/heavy hands & breath-hold break tied to arm stamina + ADS drop on `arm_exhausted`.
  4. **Concussion & Close Flyby Flinch:** directional reflexive weapon jerk (`1.2–2.8°`, `0.28 s` decay) + floating vestibular camera/weapon roll.
  5. **Pharmacology:** Adrenaline suppresses `85%` pain tremor + `+15%` faster ADS + distinct `120–145 BPM` cardiac pulse in optic; Morphine suppresses `100%` pain tremor + smooth `+25%` syrupy mouse-lag viscosity.

### Task 5: Full Verification (Rust + Java + Live GPU QA)
- Zero HUD stamina elements verified visually via `sector0-qa` in Survival & Creative.
- Verify punchy CoD burst firing, pain/arm-fracture cant & tremor via `/s0 med self fracture left_arm`, 3-jump degradation & landing dip in Survival, and instant exemption in Creative.
