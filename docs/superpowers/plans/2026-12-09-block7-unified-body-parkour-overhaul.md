# Block 7: True Unified 1P=3P Body, Parkour (Mantle/Vault/2-Block Climb), Weapon Feel & ElevenLabs Audio Overhaul — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the split 1P viewmodel/3P body renderer with a single true unified 11-bone body (1P = 3P) with on-chest armor & plate swaps, add server-validated 3-move parkour (1-block mantle, 1-block vault, 2-block wall climb), fix all 12+ weapon/animation/camera/GUI/keybind defects reported in live playtesting plus 7 hidden Block 1–6 mechanical bugs from the full codebase audit, and upgrade jump/landing/parkour/gunshot audio via ElevenLabs.

**Architecture:** One single `ArticulatedSkeleton11` drives local 1P and remote 3P rendering (no separate vanilla 1P arm, no floating 1P viewmodel arms, no detached floating mini-vest). Local camera sits at the true head/eye socket with a sealed collar cap and prone/roll clearance; ADS smoothly brings the real articulated hands and 3D optic onto the camera optical axis so Block 1 hollow scopes stay pixel-aligned. Parkour uses server-authoritative voxel geometry verification (`0x39` `BODY_ACTION_17..19`) with synchronized 1P/3P ledge-hand animations.

**Tech Stack:** Rust (`nightly-2026-09-02`, Bevy ECS on pinned `PfauLabs/mcrs` zero-fork), Java 25 / Fabric Loom `1.19.7` (`Minecraft 26.4-snapshot-7`), JUnit Jupiter `5.11.4`, ElevenLabs MCP (`elevenlabs`) + `ffmpeg` (44.1 kHz mono Vorbis `.ogg`), `sector0-qa` dual-client GPU MCP harness.

**Branch Target:** `feat/weapons-overhaul-block7-unified-body-parkour` (branched from `feat/weapons-overhaul-block6-items-hands` `d208967`; **NEVER merge into `main`** until user playtest approval).

## Global Constraints

- Zero `.unwrap()`, `.expect()`, or `panic!()` in non-test Rust code (`crates/sector0_protocol`, `crates/sector0_server`).
- Strict Rust ↔ Java `sector0:v1` lockstep parity with golden hex round-trip vectors (`BODY_ACTION_17..19`, `MAX_BODY_ACTION_KIND = 19`, parkour action opcodes).
- Never fork `mcrs`; keep all server logic in `crates/sector0_server`.
- Preserve all Block 1–6 guarantees: hollow 3D scopes with zero horizon bleed, strict diegetic dual stamina (zero HUD stamina bars, Creative/Spectator exempt), voxel `NEAREST` texture aesthetic, lossless backpack cold storage, and 0 missing-sound/shader errors in live GPU QA.
- Keybind layout: **Backpack = `B`**, **Weapon Customize = `C`**, **Fire Mode = `H`** (migrated automatically from stale `options.txt` entries with mutual exclusion so one keypress never opens two menus).

## Review Focus

1. **Unified 1P/3P ADS & 3D Optic Centering**: Bringing the rifle to the camera optical axis via the unified articulated arms must keep `ACOG`, `PSO`, `EOTech`, and `1P87` reticles pixel-centered at all look yaw/pitch angles (`-85°..+85°`) with zero shoulder/collar occlusion. *(Pinned in Task 1 & Task 6 GPU QA.)*
2. **Prone / Combat Roll / Steep Look-Down Camera Clearance**: Looking straight down (`+89°`), crawling prone against walls, or executing a `360°` combat roll must never expose a hollow torso hole, clip the chest/vest slab into the camera lens, or flash torso/shoulder quads across the screen. *(Pinned in Task 1 & Task 6 GPU QA.)*
3. **Parkour Anti-Exploit & Movement Edge Cases**: Vaulting/mantling/2-block climbing must reject solid ceilings, walls taller than 2 blocks, or distant (>0.65 m) non-adjacent ledges (preserving normal jumping when not flush against a block), respect leg/arm stamina in survival, and never clip the player into blocks or trigger phantom fall/landing damage. *(Pinned in Task 2.)*
4. **GUI Open Continuity & Input Release**: Opening inventory (`E`), backpack (`B`), plate menu (`G`), medical screen (`` ` ``), or chat mid-reload/sprint/ADS must release stuck ADS/sprint flags immediately while keeping active reload/gear/hand animations ticking smoothly without freezing. *(Pinned in Task 4.)*
5. **Single-Mag Reload & Zero Audio Spam**: Neither AK-12 nor M4A1 may ever show `slot_mag` and `slot_mag_extra` simultaneously on any reload keyframe; normal flat-ground jumps and minor bumps must never trigger `PLAYER_LAND_HEAVY`, and breathing/limp vocals must never double-layer or fire while prone. *(Pinned in Task 3, Task 4 & Task 5.)*

---

## Task 1: True Unified 1P = 3P Articulated Body, Sealed Torso, On-Chest Armor & In-Vest Plate Swap

**Files:**
- Modify: `client/src/main/java/com/sector0/client/render/ArticulatedPlayerPose.java`
- Modify: `client/src/main/java/com/sector0/client/render/ArticulatedPlayerRenderer.java`
- Modify: `client/src/main/java/com/sector0/client/gear/GearWorldRenderer.java`
- Modify: `client/src/main/java/com/sector0/client/radio/EquipmentWorldRenderer.java`
- Modify: `client/src/main/java/com/sector0/client/weapon/WeaponWorldRenderer.java`
- Modify: `client/src/main/java/com/sector0/client/mixin/GameRendererMixin.java`
- Test: `client/src/test/java/com/sector0/client/render/ArticulatedPlayerPoseTest.java`, `client/src/test/java/com/sector0/client/render/HeldItemPosesAndGripsTest.java`

**Interfaces:**
- Produces:
  - `ArticulatedPlayerPose.FirstPersonVisibilityMask` with `renderArms = true` in ALL unified on-foot states (no separate client viewmodel arm toggle).
  - `ArticulatedPlayerRenderer.submitUnifiedFirstPersonBodyAndHands(...)`: single authoritative local 1P pass rendering torso (sealed collar cap), legs, both articulated arms, worn vest/plates/backpack (including 1P NVG visor flip on `K`), and all held items (firearms, equipment, medical, provisions, gear) from the exact same `ArticulatedSkeleton11` seen in 3P.
  - `GearWorldRenderer.submitOnChestPlateSwap(...)`: animates the real worn vest's `flap_front` opening and drives the real articulated hands to insert/extract the 3D ballistic plate straight into/out of the player's own chest pocket.

- [ ] **Step 1: Write failing unit tests for unified 1P body invariants**
  - Test that `resolveFirstPersonMask(...)` keeps `renderArms = true` across empty hands, 1H/2H items, gear, and firearms (suppressing vanilla 1P arm completely).
  - Test that 1P torso collar cap is sealed (no `omitTopCap` hollow hole) and `DEFAULT_FP_REAR_OFFSET_M` keeps worn `vest_6b45` front surface strictly in front of camera downward sightline (`z_cam < -0.02 m` when pitching down `>= 45°`).
  - Test that 1P prone shifts camera anchor cleanly ahead of shoulders (clamped against front solid walls) and combat roll hides/offsets camera-intersecting torso/shoulder geometry while keeping arms/ground readable.
- [ ] **Step 2: Run tests to verify failure** (`cd client; .\gradlew.bat test --tests "*ArticulatedPlayerPoseTest*" --tests "*HeldItemPosesAndGripsTest*" --no-daemon`).
- [ ] **Step 3: Implement Unified 1P = 3P Body & Hands Pipeline**
  - Suppress vanilla 1P arm (`vanillaRenderer.submitHandsWithItems`) whenever `ArticulatedPlayerRenderer` is active (eliminating 2 right hands!) and delete `trySubmitUnarmedProneCrawlHands` (eliminating 4 prone crawl hands!).
  - Seal 1P torso/jacket/vanilla-armor collar top cap (`omitTopCap = false` with recessed dark collar UV just below eye level) so looking straight down never X-rays into a hollow chest.
  - Tune `DEFAULT_FP_REAR_OFFSET_M` (`0.24 m -> 0.11 m` with smooth pitch-down forward settle) and remove the erroneous `+0.025 m` rear push on 1P local vest in `GearWorldRenderer` so worn vests & plates are ALWAYS visible when looking down.
  - Rewrite 1P plate swap, vest equip/unequip, helmet equip, and backpack open/close to animate directly on the player's real `ArticulatedSkeleton11` chest/arms (removing detached floating view-space mini-vest & floating 2D arms) + render 1P NVG binocular visor flipdown on `K`.
  - Unify 1P held weapons, equipment, medical, provisions, and gear directly onto `ArticulatedSkeleton11` wrists/cradles (with smooth ADS optical-axis convergence for firearms so all 4 Block 1 3D scopes remain dead-center at all angles!).
  - Fix 1P prone torso-in-face slab (forward camera eye clearance + lowered chest plane in prone) and combat roll camera clipping (clean roll camera/body clearance so torso never cuts the near-plane).
  - Extend unified 1P body to render seated open-top vehicle legs/torso, swim/climb continuity, and knocked-down/ragdoll limbs instead of vanishing.
- [ ] **Step 4: Run full Java test suite (`gradlew test --no-daemon`) and commit.**

---

## Task 2: Parkour System — 1-Block Mantle, 1-Block Vault & 2-Block Wall Climb (Server + Protocol + Unified 1P/3P Animations)

**Files:**
- Modify: `crates/sector0_protocol/src/messages.rs`, `crates/sector0_protocol/src/codec.rs`, `crates/sector0_protocol/tests/wire_roundtrip.rs`
- Modify: `client/src/main/java/com/sector0/client/protocol/Sector0Messages.java`, `Sector0Codec.java`, `Sector0CodecTest.java`
- Create: `crates/sector0_server/src/parkour.rs` (pure voxel geometry detector & trajectory solver + unit tests)
- Modify: `crates/sector0_server/src/lib.rs`, `crates/sector0_server/src/weapon_plugin.rs`
- Create: `client/src/main/java/com/sector0/client/input/ParkourController.java` (pure client detection, double-space 2B climb trigger, smooth kinematic arc)
- Modify: `client/src/main/java/com/sector0/client/input/Sector0Keybinds.java`, `client/src/main/java/com/sector0/client/render/ArticulatedPlayerPose.java`, `client/src/main/java/com/sector0/client/render/HeldItemPoseLibrary.java`, `client/src/main/java/com/sector0/client/weapon/WeaponProceduralPhysics.java`
- Test: `crates/sector0_server/src/parkour.rs` unit tests, `client/src/test/java/com/sector0/client/input/ParkourControllerTest.java`

**Interfaces:**
- Protocol `sector0:v1`:
  - `BODY_ACTION_MANTLE_1B = 17`, `BODY_ACTION_VAULT_1B = 18`, `BODY_ACTION_CLIMB_2B = 19` (`MAX_BODY_ACTION_KIND = 19`).
  - Client `WeaponActionRequest` opcodes: `ACTION_PARKOUR_MANTLE_1B = 14`, `ACTION_PARKOUR_VAULT_1B = 15`, `ACTION_PARKOUR_CLIMB_2B = 16`.
- Pure solver `ParkourProbeResult { NONE, MANTLE_1B, VAULT_1B, CLIMB_2B }`:
  - **1-block close mantle (`MANTLE_1B`)**: solid 1-block step directly ahead within `<= 0.65 m` of player AABB front, `>= 2` blocks of air above ledge, solid top landing behind/on block, grounded + pressing `Space` + forward (`> 0.65 m` away executes normal jump!). Duration `0.42 s`, stamina cost `8` leg / `6` arm (Creative exempt).
  - **1-block vault (`VAULT_1B`)**: 1-block-tall single-block obstacle directly ahead (`<= 0.72 m`), `>= 2` blocks air on top AND `>= 2` blocks air/clear landing space on far side (`+1.15..+1.55 m` past block), grounded + pressing `Space` + forward -> smooth vault straight OVER the block to the far side (`0.48 s`, stamina `11` leg / `9` arm).
  - **2-block wall climb (`CLIMB_2B`)**: solid 2-block-tall wall ahead within `<= 0.78 m` that player is looking toward (`|yawDelta| <= 42°`), `>= 2` blocks of air on top of block 2 -> player jumps and presses **`Space` a second time** while airborne near the ledge (`yRel ∈ [0.25, 1.35] m`) -> double-hand ledge grab & haul-up onto the 2-block top (`0.68 s`, stamina `16` leg / `18` arm).

- [ ] **Step 1: Write failing protocol round-trip tests (Rust + Java) and pure parkour geometry tests** (verifying 1B close mantle vs far normal jump, 1B open-back vault vs 1B solid-back mantle, 2B airborne double-space climb vs 3B wall rejection vs blocked-ceiling rejection).
- [ ] **Step 2: Run tests to verify failure.**
- [ ] **Step 3: Implement protocol constants/codecs, server-authoritative voxel validator + stamina/broadcast hooks, `ParkourController`, and unified 1P/3P ledge-hand animations & camera lift/nod.**
- [ ] **Step 4: Run `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test -p sector0_protocol`, `cargo test -p sector0_server --lib`, and `gradlew test --no-daemon`, then commit.**

---

## Task 3: Rifle Feel Overhaul — Low-Ready Sprint Only, Smooth Hipfire Recoil, Clean Single-Mag Reload, Prone Aim & Dynamic Jump Pose

**Files:**
- Modify: `assets/weapons/ak12_2023/ak12_2023.animation.json`, `assets/weapons/m4a1_block2/m4a1_block2.animation.json`
- Modify: `client/src/main/java/com/sector0/client/weapon/WeaponProceduralPhysics.java`
- Modify: `client/src/main/java/com/sector0/client/weapon/WeaponClientState.java`
- Modify: `client/src/main/java/com/sector0/client/weapon/WeaponWorldRenderer.java`
- Modify: `client/src/main/java/com/sector0/client/render/ArticulatedPlayerPose.java`
- Modify: `client/src/main/java/com/sector0/client/input/Sector0Keybinds.java`
- Test: `client/src/test/java/com/sector0/client/weapon/WeaponReloadAndRecoilTest.java` (new/expanded)

- [ ] **Step 1: Write failing unit tests**
  - Verify across every `0.02 s` sample of `reload_tactical` and `reload_dry` on BOTH `ak12_2023` and `m4a1_block2` that `slot_mag.scale > 0.05` and `slot_mag_extra.scale > 0.05` are **NEVER** true simultaneously!
  - Verify sprint never selects high-port upward muzzle lift (always low-ready downward cant) and 3P left/right sprint wrists move coherently without seesawing `boreDir`.
  - Verify hipfire recoil peak pitch velocity & camera recovery smoothness (zero `85 ms` violent down-snap!) and prone 3P firearm pose responds cleanly to `headPitch` & `fireKick`.
  - Verify airborne 3P pose varies continuously with vertical velocity/air time (no static statue).
- [ ] **Step 2: Run tests to verify failure.**
- [ ] **Step 3: Implement all rifle feel & animation fixes**
  - **Reload dual-mag pop-in fix**: re-key `slot_mag_extra` in `ak12_2023.animation.json` and `m4a1_block2.animation.json` (`reload_tactical` & `reload_dry`) so the old mag drops completely to pouch (`scale = 0`) BEFORE the fresh mag spawns down at the pouch (`scale 0 -> 1`) and rises smoothly into the magwell!
  - **Sprint always low-ready + calm sway + reload stride**: route all sprinting through smooth low-ready carry (disable upward `tac_sprint_loop` muzzle-up pose & remove double-stacked `camera` bone + `cameraBob` shake); fix 3P sprint arm symmetry in `ArticulatedPlayerPose` so left/right arms sway together with the rifle; gate sprint & `+8%` velocity boost on `!ws.isReloading()` while keeping subtle natural footstep bob during reloads (no gliding!).
  - **Smooth hipfire recoil**: pass `adsT` into `WeaponProceduralPhysics.onShot`, tone hipfire visual spring pitch/roll to match ADS control (`0.55×` vertical kick, damped `ζ = 0.85`, smooth `0.32 s` exponential recovery instead of `85 ms` snap-down), and calm the `fire` clip pitch/camera bounce.
  - **Prone rifle & dynamic jump**: remove `ArticulatedPlayerPose` prone early-return so 3P prone rifles track `headPitch`/`fireKick` smoothly; add velocity hysteresis (`0.32 / 0.15 m/s`) on `localCrawling`; replace static airborne 3P pose with velocity-driven launch/apex/brace cycle + add 1P airborne locomotion clip handling.
- [ ] **Step 4: Run full Java tests and commit.**

---

## Task 4: Input/GUI Freeze Fix, Keybind Migration (`B`/`C`/`H`) & All 7 Hidden Block 1–6 Mechanical Fixes

**Files:**
- Modify: `client/src/main/java/com/sector0/client/input/Sector0Keybinds.java`
- Modify: `client/src/main/java/com/sector0/client/mixin/GameRendererMixin.java`
- Modify: `client/src/main/java/com/sector0/client/gear/PlateCarrierScreen.java`, `BackpackScreen.java`
- Modify: `client/src/main/java/com/sector0/client/weapon/WeaponClientState.java`, `WeaponProceduralPhysics.java`, `WeaponWorldRenderer.java`
- Modify: `client/src/main/java/com/sector0/client/audio/MedicalAudioController.java`, `Sector0AudioEngine.java`
- Modify: `client/src/main/java/com/sector0/client/vfx/ColdBreathController.java`, `MuzzleBlastPool.java`
- Modify: `crates/sector0_server/src/vehicle_plugin.rs`
- Test: `client/src/test/java/com/sector0/client/input/Sector0KeybindsTest.java` (new/expanded), `crates/sector0_server/src/vehicle_plugin.rs` unit test

- [ ] **Step 1: Write failing tests**
  - Keybind matrix & migration test: Backpack=`B`, Customize=`C`, FireMode=`H` (zero infantry collisions, stale `options.txt` auto-migration, mutual exclusion).
  - Landing threshold test: flat jump (`airTimeS = 0.42 s`, `fallSpeed = 3.8 m/s`) produces `landingSoundImpact == 0.0f`; real drop (`fallSpeed >= 5.2 m/s`) produces `> 0.0f` with `0.7 s` cooldown.
  - GUI open test: opening a non-pausing screen clears `adsActive`/`sprintActive`/`holdBreathActive` without stopping `WeaponAnimationGraph` or active reloads.
  - Server vehicle exit test: dismounting resets `PlayerStanceServerState` to `Standing` (`rolling=false, crawling=false`) and `PlayerGearRuntime.backpack_open = false`.
- [ ] **Step 2: Run tests to verify failure.**
- [ ] **Step 3: Implement all fixes**
  - **GUI animation continuity**: step `WeaponAnimationGraph`, `WeaponClientState`, `GearClientState`, and `MedicalUseAnimController` unconditionally on render/client tick even when `mc.screen != null`; release transient held flags (`adsActive`, `holdBreathActive`, `sprintActive`) cleanly on screen open; allow `G` and `B` to toggle-close `PlateCarrierScreen` and `BackpackScreen`; stop `PlateCarrierScreen` from auto-closing on every button click.
  - **Keybind cleanup**: move `DEFAULT_KEY_BACKPACK_OPEN = KEY_B`, `DEFAULT_KEY_CUSTOMIZE = KEY_C`, `DEFAULT_KEY_FIRE_MODE = KEY_H`; add one-time migration for stale `options.txt` collisions (`H`, `B`, `F`, `LAlt`); enforce strict mutual exclusion between customize & backpack.
  - **7 hidden Block 1–6 bugs**:
    1. Deduplicate `wall_retract` procedural `+0.24 m Z` pushback when clip is active + wire `isObstructionFireBlocked` (`>= 0.55`).
    2. Add `0.35 s` dwell & `0.15/0.35 m/s` velocity hysteresis to `cover_mount` (stops `SFX_REST_TOUCH` chatter).
    3. Block `melee_bash` (`V`) while prone/crawling/reloading; play `SFX_BARREL_BUMP` only on real impact (not whiff!); gate `mag_check` (`J`) SFX & packet on `ws.triggerMagCheck() == true`.
    4. Fix landing audio spam (`fallSpeed >= 5.2 m/s`, drop bogus `airTimeS * 8.5f`, add `0.7 s` cooldown).
    5. Deduplicate heavy-breath + exertion-breath vocal overlap; gate `VOICE_LIMP_GRUNT` on `!prone`; push 1P `ColdBreathController` spawn ahead (`0.42 m` fwd, `>= 1.15 * playerVel`) so sprint never runs face into own steam.
    6. Reset stance & `backpack_open` cleanly on `SeatActionKind::Exit` in `vehicle_plugin.rs`.
    7. Prevent silent hotbar hide of a live cooking grenade (`GRENADE_CONTROLLER`).
- [ ] **Step 4: Run Rust & Java test suites and commit.**

---

## Task 5: ElevenLabs Audio Upgrade — Jump, Heavy Landing, Parkour SFX & Varied AK-12 / M4A1 Gunshots

**Files:**
- Modify/Create: `client/src/main/resources/assets/sector0/sounds/player/voice/jump_effort_1..4.ogg`
- Modify/Create: `client/src/main/resources/assets/sector0/sounds/player/land_heavy_1..3.ogg`
- Create: `client/src/main/resources/assets/sector0/sounds/player/mantle_grab_1..3.ogg`, `vault_whoosh_1..3.ogg`, `climb_heave_1..3.ogg`
- Modify: `client/src/main/resources/assets/sector0/sounds/weapon/ak12_shot_near_1..4.ogg`, `m4a1_shot_near_1..4.ogg`
- Modify: `client/src/main/resources/assets/sector0/sounds.json`, `client/src/main/java/com/sector0/client/audio/Sector0AudioEngine.java`
- Test: `client/src/test/java/com/sector0/client/audio/Sector0AudioManifestTest.java` (verify every referenced `.ogg` exists & decodes cleanly)

- [ ] **Step 1: Generate all audio assets via `elevenlabs` MCP** (`get_more_tools` -> sound-effects / speech tools), convert cleanly via `ffmpeg` to 44.1 kHz mono Vorbis `.ogg` (normalized loudness, zero clipping/clicks), and **audition every generated asset with `read_file`**!
  - `jump_effort_1..4.ogg`: natural subtle tactical gear/boot push-off + light muted exertion (zero robotic/procedural tone).
  - `land_heavy_1..3.ogg`: weighty tactical boot + plate-carrier thud for drops `>= 1.5` blocks.
  - `mantle_grab_1..3.ogg`, `vault_whoosh_1..3.ogg`, `climb_heave_1..3.ogg`: gloved hand-plant on stone/concrete + tactical gear vault/heave foley.
  - `ak12_shot_near_1..4.ogg` & `m4a1_shot_near_1..4.ogg`: 4 genuinely distinct near-field rifle reports per weapon (varied crack sharpness, low punch, and receiver resonance) + widen `Sector0AudioEngine` shot pitch randomization (`0.95..1.05`) and layer bolt clack variance.
- [ ] **Step 2: Wire new parkour SoundEvents in `sounds.json` & `Sector0AudioEngine.java`, run audio manifest tests, and commit.**

---

## Task 6: Full Build, Dual-Client Live GPU QA, Independent `pro` Review & Live Server Restart

- [ ] **Step 1: Build & verify everything**: `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test -p sector0_protocol`, `cargo test -p sector0_server --lib`, `cargo build --bin sector0_server`, and `cd client; .\gradlew.bat test jar --no-daemon`.
- [ ] **Step 2: Run Dual-Client Live GPU QA (`sector0-qa`, `QaAlpha` + `QaBravo`, 1280×720)** inspecting every screenshot via `read_file`:
  - Empty hands 1P looking straight down (ONLY 1 right hand, sealed opaque torso, worn vest clearly visible!).
  - 1P plate insert/remove straight into own chest vest (vest stays on body, hands slide plate into chest pocket!).
  - 1P/3P 2H backpack, IFAK, tablet (arms visibly attached to shoulders in 1P AND 3P!).
  - 1P/3P rifle sprint (low-ready muzzle down, calm sway, coherent 3P arms!), ADS 3D optics (`ACOG` & `EOTech` dead-center!), hipfire burst, single-mag reload sequence (zero dual-mag!), and reload-while-moving stride.
  - 1P/3P prone & crawl (zero torso slab in face, stable aimed rifle!).
  - 1P/3P combat roll (zero body clipping!) and mid-air jump pose (non-frozen legs/arms!).
  - 1P/3P Parkour: 1-block close mantle, 1-block open-back vault, and 2-block double-space wall climb!
  - Active reload/gear animation continuing smoothly while inventory (`E`) / plate menu (`G`) / backpack (`B`) is open!
  - 0 Sector-0/shader/sound errors in logs; stop all QA instances cleanly.
- [ ] **Step 3: Pass fresh independent `pro` Code, Animation & Visual Quality Reviewer (`VERDICT: APPROVED`)** (fixing & re-verifying any Critical/Important finding).
- [ ] **Step 4: Restart the local `sector0_server.exe` daemon on port `25565` with the new build** (keeping branch unmerged from `main` for user playtesting).
