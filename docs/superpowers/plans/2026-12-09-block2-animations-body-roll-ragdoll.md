# Block 2: Keyframed 1P Weapon Animations, 2-Segment 3P/1P Body, Roll/Prone Wall Safety & Stabilized Ragdoll Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use `superpowers:executing-plans` (with parallel subagents for independent tracks, final review, GPU QA, and the mandatory `Animation Quality Reviewer` gate) or `superpowers:subagent-driven-development`. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Deliver CoD/TACZ-grade keyframed 1P weapon animations (`WeaponAnimationGraph`, `camera` bone, 2-segment 1P arms, real timed `put_away`/`draw`/`draw_first`, tactical sprint, inspect, melee bash), an 11-bone 2-segment articulated 3P player body (`ArticulatedPlayerRenderer` with segmented armor, migrated `Sector0EquipmentLayer`, and visible 1P legs/body), full `0x36`/`0x39`/`0x3B` network sync, wall-safe combat roll & prone/crawl, and jitter-free / wall-proof `HumanoidRagdollSolver` — gated by a mandatory separate `Animation Quality Reviewer` subagent.

**Architecture:** Extend `sector0:v1` with C→S `0x36 PlayerMovementEventMsg` and S→C `0x39 PlayerBodyAnimSyncMsg` / `0x3B PlayerCombatFlinchMsg` in strict Rust↔Java lockstep; build a 3-layer compositing `WeaponAnimationGraph` (`BaseLocomotionLayer`, `ActionLayer`, `AdditiveLayer`) with Catmull-Rom/cubic easing and `sound_effects` timeline driving the Block 1 canonical rifle skeleton + 2-segment `FirstPersonArmRenderer` + `CameraMixin` `camera` bone; replace vanilla `PlayerModel` for combat/on-foot poses with an 11-bone 2-segment `ArticulatedPlayerRenderer` (with clean fallback for swim/elytra/climb/sleep/passenger) that also renders visible 1P body/legs; and upgrade `HumanoidRagdollSolver.PbdSkeleton.step()` to 4-substep 3D sphere-vs-AABB MTV + XPBD split-impulse with latched handedness.

**Tech Stack:** Rust (`nightly-2026-09-02`, `sector0_protocol`, `sector0_weapons`, `sector0_server`), Java 25 (Fabric MC `26.4-snapshot-7`, RenderPearl, JOML, JUnit 5), Bedrock `.animation.json`, `sector0-qa` MCP.

**Spec:** [docs/superpowers/specs/2026-12-09-weapons-animations-immersion-overhaul-design.md](../specs/2026-12-09-weapons-animations-immersion-overhaul-design.md) (§1.5, §2.2, §4.1–§4.5, §8.1, §8.2 Block 2). *(Blocks 3–5 follow sequentially after Block 2 lands.)*

## Global Constraints
- **Pure Rust crates:** `sector0_protocol` and `sector0_weapons` MUST NOT depend on `bevy`, `tokio`, or `mcrs_*`; no `unwrap()`/`expect()`/`panic!()` outside `#[cfg(test)]`; all floats guarded with `is_finite()`.
- **Protocol `sector0:v1` lockstep:** Existing `0x01..0x35` (C→S) and `0x01..0x37` (S→C) MUST NOT change wire layout; new Block 2 IDs are strictly C→S `0x36`, S→C `0x39`, S→C `0x3B` (leaving `0x38`/`0x3A` reserved for Blocks 3/4).
- **Visual aesthetic:** Strict voxel/pixel-art Minecraft style (`NEAREST`, `64×64` Classic/Slim player skins with joint end-cap UVs so bending elbows/knees have zero seam holes).
- **Melee bash damage invariant:** `melee_bash` deals strictly **`14.0 HP`** `DamageCause::BluntImpact` (below `sector0_medical/src/damage.rs:371`'s `15.0 HP` fracture threshold) in a `60°` cone within `2.0 m` on both players and `RagdollNpc`.
- **1P camera comfort & visibility:** Combat roll camera NEVER spins `360°` (clamped nod `+38°` / bank `±34°..±55°`); 1P visible body hides `head` and active-weapon arms and clamps rear camera offset via `SolidBlockQuery` so the torso NEVER clips into ADS or behind walls.
- **No rubber-banding:** Server `clamp_impaired_player_movement` MUST grant headroom for validated combat roll and `+10%` tactical sprint; `put_away`/`draw`/`draw_first` hotbar queue MUST coordinate cleanly with grenades and medical screens without locking slots.
- **Mandatory Gate (§8.1):** Block 2 CANNOT close until a **separate fresh `Animation Quality Reviewer` subagent** inspects keyframe curves, 1P↔3P integrity, and live `sector0-qa` GPU screenshot sequences and returns `APPROVED`.

## Review Focus
- **Rapid hotbar mashing (`1→2→3→1`) or grenade/medical screen open during `put_away`:** Queuing `pendingHotbarSlot` must never deadlock hotbar selection, drop the target slot, or replay `draw_first` twice for the same `sector0_nonce` → pinned by Task 3's `hotbarQueueHandlesRapidSwitchCancelAndOneTimeDrawFirst`.
- **On-foot `V` (`melee_bash`) vs `lrfPing` UAV feed keybind conflict:** Pressing `V` while holding a Sector-0 rifle must trigger `melee_bash` (NOT hijack the screen into UAV feed), while unarmed/controller/FPV-goggles `V` preserves UAV access → pinned by Task 3's `weaponKeybindMatrixIncludesInspectAndMeleeWithoutUavConflict`.
- **1P visible torso/legs clipping into walls or blocking ADS when looking down:** Leaning back against a wall or aiming downward must shrink rear offset via `SolidBlockQuery`, hide `head` + held-item 3P arms, and keep ADS clear → pinned by Task 4's `firstPersonBodyHidesHeadAndActiveArmsAndClampsAgainstBackWall`.
- **Prone narrow-niche double-wall clipping (wall behind AND wall ahead):** Pushing forward from a rear wall must never shove the player's head into a front wall, and 3P legs must fold/tuck knees when squeezed → pinned by Task 1's `prone_front_and_rear_wall_niche_never_clips` and Task 4's `proneNarrowNicheTucksKneesWithoutWallProtrusion`.
- **Ragdoll explosive launch into a wall or multi-second floor impact jitter:** Ragdoll nodes must never penetrate `world.isSolid` walls, never teleport onto a wall top (`+0.65 m` bug), and settle cleanly without bouncing or flipping `handedness` → pinned by Task 5's `pbdSkeletonBlocksWallPenetrationPreventsRoofTeleportAndSettlesWithoutJitter`.

---

## File Structure

| File | Responsibility |
|---|---|
| `crates/sector0_protocol/src/{messages,codec}.rs` + `client/.../protocol/{Sector0Messages,Sector0Codec}.java` | Lockstep `0x36 PlayerMovementEvent`, `0x39 PlayerBodyAnimSync`, `0x3B PlayerCombatFlinch` wire types & finite/tag validation |
| `crates/sector0_weapons/src/stance.rs` | Front `0.65 m` + rear `0.95 m` continuous prone wall-clearance & narrow-niche knee-tuck ratio helper |
| `crates/sector0_server/src/{weapon_plugin,medical_plugin}.rs` | `0x36` handler (roll/tac-sprint/inspect/melee_bash/holster/draw), `0x39` observer broadcast, `0x3B` flinch + `14 HP` melee bash, per-nonce `draw`/`draw_first` fire lockout (`0.35s`/`0.55s`), roll/tac-sprint speed headroom in `clamp_impaired_player_movement`, continuous prone wall safety |
| `client/.../medical/MedicalAssetRegistry.java` | Extend `Keyframe3`/`BoneTrack`/`AnimationClip` to parse `lerp_mode` (`catmullrom`/`cubic`), `"hold_on_last_frame"`, and `sound_effects` timestamps (backward-compatible!) |
| `client/.../weapon/WeaponAnimationGraph.java` | New 3-layer compositing 1P animation graph (`BaseLocomotionLayer`, `ActionLayer`, `AdditiveLayer`) with `0.08–0.18 s` crossfades, `camera` bone output, and sound cue emission |
| `assets/weapons/{ak12_2023,m4a1_block2}/*.animation.json` | Full CoD/TACZ keyframed clip suite driving `camera`, 2-segment 1P arms, `weapon_root`/`weapon_body`, `slot_mag`, `slot_mag_extra`, `bolt_carrier`, `charging_handle`, `bolt_catch`, `eject_port_flap`, `trigger`, `fire_selector` with `sound_effects` |
| `client/.../weapon/FirstPersonArmRenderer.java` | New 2-segment `upper_arm` + `forearm` 1P skin renderer (`Classic`/`Slim` + sleeves + joint end-cap UVs) driven by `*_arm_root`/`*_forearm` + 2-bone analytic IK wrist alignment for grips/mag |
| `client/.../weapon/{WeaponClientState,WeaponWorldRenderer,WeaponProceduralPhysics}.java` | Timed `put_away`/`draw`/`draw_first` hotbar queue, `drawnNonces`, tac-sprint, inspect, melee bash, flinch reaction, non-centrifuge roll camera (`+38°` / `±34°..±55°`), AABB wall-safe roll dampening, driving 1P rifle from `WeaponAnimationGraph` |
| `client/.../mixin/{MinecraftMixin,MouseHandlerMixin,CameraMixin}.java` | Intercept `1–9`/pick-block/scroll for timed `put_away`, inject `camera` bone (`1 - adsT * 0.7`) + `0x3B` flinch kick + bounded roll camera |
| `client/.../input/Sector0Keybinds.java` + `client/.../state/ClientWorldState.java` | Add `Y` inspect, `V` melee bash (yielding on-foot UAV `lrfPing` cleanly when holding firearm), tac-sprint detection, `0x36` emit & heartbeat (`5 Hz`), `0x39`/`0x3B` state storage |
| `client/.../render/{ArticulatedPlayerPose,ArticulatedPlayerRenderer}.java` | New 11-bone 2-segment pose solver + renderer (`Classic`/`Slim` + overlays + end-cap UVs + segmented vanilla/dyed armor + migrated `Sector0EquipmentLayer` + visible 1P body/legs with `showFirstPersonBody` toggle) |
| `client/.../mixin/{AvatarRendererMixin,PlayerModelMixin}.java` + `client/.../render/{Sector0WorldRenderer,Sector0ShaderConfig}.java` | Route combat/on-foot 3P avatars to `ArticulatedPlayerRenderer` (vanilla fallback for swim/elytra/climb/sleep/passenger), submit visible 1P body/legs, persist `showFirstPersonBody` (default `true`) |
| `client/.../vfx/HumanoidRagdollSolver.java` | 4-substep 3D voxel sphere-vs-AABB MTV + swept wall collision, `+0.18 m` capped floor probe, grounded `invMass * 0.15`, XPBD split-impulse, latched handedness, `0.35 s` sleep hysteresis & all-node wake |
| `client/src/test/.../{WeaponAnimationGraphTest,ArticulatedPlayerPoseTest,HumanoidRagdollSolverTest,WeaponCustomizeSlotResolverTest,Sector0CodecTest}.java` | Full TDD regression coverage for protocol, 1P animation graph, hotbar queue, 3P/1P 11-bone poses, and jitter-free/wall-proof ragdoll |

---

### Task 1: Protocol `sector0:v1` Lockstep (`0x36`, `0x39`, `0x3B`) & Server Authority (Rust + Java)

**Files:**
- Modify: `crates/sector0_protocol/src/messages.rs:417-511, 1597-1752`
- Modify: `crates/sector0_protocol/src/codec.rs:325-336, 593-604, 1092-1103, 1480-1492`
- Modify: `client/src/main/java/com/sector0/client/protocol/Sector0Messages.java:384-394, 792-813, 3374-3380`
- Modify: `client/src/main/java/com/sector0/client/protocol/Sector0Codec.java:415-423, 621-630, 1037-1046, 1350-1360`
- Modify: `crates/sector0_weapons/src/stance.rs:1-310`
- Modify: `crates/sector0_server/src/weapon_plugin.rs:231-251, 800-815, 1401-1626, 2927-3132, 3383-3432`
- Modify: `crates/sector0_server/src/medical_plugin.rs:700-796`
- Modify: `client/src/main/java/com/sector0/client/state/ClientWorldState.java:1785-1804`
- Test: `crates/sector0_protocol/tests/` (codec roundtrip), `crates/sector0_weapons/tests/stance_and_recoil.rs`, `crates/sector0_server/src/weapon_plugin.rs` (`#[cfg(test)]`), `client/src/test/java/com/sector0/client/protocol/Sector0CodecTest.java`

**Interfaces:**
- Consumes: Existing `sector0:v1` big-endian framing, `PlayerMedicalDamageEvent`, `RagdollNpc`, `StanceControllerState`.
- Produces:
  - C→S `0x36 PlayerMovementEventMsg`: `movement_flags: u8` (`bit0=SPRINTING, bit1=TAC_SPRINTING, bit2=HOLD_BREATH, bit3=ADS_HELD`), `event_kind: u8` (`0=StateUpdate, 1=Jump, 2=Roll, 3=Inspect, 4=MeleeBash, 5=HolsterStart, 6=DrawStart`), `roll_dir_x_q: i8`, `roll_dir_z_q: i8`.
  - S→C `0x39 PlayerBodyAnimSyncMsg`: `entity_id: u32`, `locomotion_flags: u16` (`bit0=SPRINTING, bit1=TAC_SPRINTING, bit2=CROUCHING, bit3=PRONE, bit4=CRAWLING, bit5=ADS, bit6=ROLLING, bit7=ROLL_PRONE, bits8..9=LIMP_MODE, bit10=MOVING, bit11=AIRBORNE`), `action_kind: u8` (`0=None, 1=Holster, 2=Draw, 3=DrawFirst, 4=ReloadTac, 5=ReloadDry, 6=MagCheck, 7=Inspect, 8=MeleeBash, 9=FireMode, 10=TacToggle`), `action_progress_q: u8`, `roll_dir_x_q: i8`, `roll_dir_z_q: i8`, `roll_progress_q: u8`, `fire_seq: u16`.
  - S→C `0x3B PlayerCombatFlinchMsg`: `attacker_id: u32`, `dir: [f32; 3]`, `strength_01: f32`, `cancel_ads: bool`.
  - `sector0_weapons::stance::compute_prone_wall_adjustment(rear_clear_m: f32, front_clear_m: f32) -> ProneWallAdjustment { push_forward_m: f32, knee_tuck_01: f32 }`.
  - `ClientWorldState`: `bodyAnimState(int entityId) -> Optional<PlayerBodyAnimSync>`, `drainPendingCombatFlinches() -> List<PlayerCombatFlinch>`.

- [ ] **Step 1: Write failing Rust & Java codec roundtrip + validation tests for `0x36`, `0x39`, `0x3B`, plus failing `stance.rs` front/rear narrow-niche test (`prone_front_and_rear_wall_niche_never_clips`) and server unit tests for `melee_bash` (`14 HP` < `15 HP` fracture threshold, `0x3B` emitted), `draw`/`draw_first` lockout (`0.35s`/`0.55s`), and roll/tac-sprint speed headroom**
- [ ] **Step 2: Run Rust & Java tests to verify RED failure**
  - Run: `cargo test -p sector0_protocol -p sector0_weapons` & `cd client; .\gradlew.bat test --tests "com.sector0.client.protocol.Sector0CodecTest" --no-daemon`
  - Expected: FAIL (missing variants/records/functions).
- [ ] **Step 3: Implement `0x36`, `0x39`, `0x3B` in Rust + Java lockstep, `compute_prone_wall_adjustment` in `stance.rs`, server handlers & movement headroom in `weapon_plugin.rs` / `medical_plugin.rs`, and `ClientWorldState` apply/accessors**
  - Enforce roll cooldown (`1.15 s`), `Downed`/dual-broken-legs block, `draw`/`draw_first` fire lockout (`0.35 s`/`0.55 s`), `14.0 HP` melee bash, and roll/`+10%` tac-sprint speed headroom immediately; stamina-pool gating (`leg_stamina`/`arm_stamina`) plugs cleanly into these same gates in Block 3.
- [ ] **Step 4: Run Rust & Java tests to verify GREEN**
  - Run: `cargo test -p sector0_protocol -p sector0_weapons -p sector0_server --lib weapon_plugin` & `cd client; .\gradlew.bat test --tests "com.sector0.client.protocol.Sector0CodecTest" --no-daemon`
  - Expected: PASS with 0 warnings.
- [ ] **Step 5: Commit Task 1**
  - `git add crates/sector0_protocol crates/sector0_weapons crates/sector0_server/src/weapon_plugin.rs crates/sector0_server/src/medical_plugin.rs client/src/main/java/com/sector0/client/protocol client/src/main/java/com/sector0/client/state/ClientWorldState.java client/src/test/java/com/sector0/client/protocol/Sector0CodecTest.java`
  - `git commit -m "feat(protocol,server): add 0x36/0x39/0x3B body anim sync, melee bash, draw lockout & prone wall clearance"`

---

### Task 2: `WeaponAnimationGraph` Engine, Extended Keyframe Parser & CoD/TACZ Clip Library (`ak12_2023`, `m4a1_block2`)

**Files:**
- Modify: `client/src/main/java/com/sector0/client/medical/MedicalAssetRegistry.java:93-215, 573-684`
- Create: `client/src/main/java/com/sector0/client/weapon/WeaponAnimationGraph.java`
- Modify: `assets/weapons/ak12_2023/ak12_2023.animation.json`
- Modify: `assets/weapons/m4a1_block2/m4a1_block2.animation.json`
- Create: `client/src/test/java/com/sector0/client/weapon/WeaponAnimationGraphTest.java`

**Interfaces:**
- Consumes: Block 1 canonical rifle skeleton (`camera`, `right_arm_root`/`right_forearm`, `left_arm_root`/`left_forearm`, `weapon_root`, `weapon_body`, `bolt_carrier`, `charging_handle`, `bolt_catch`, `eject_port_flap`, `slot_mag`, `slot_mag_extra`, `trigger`, `fire_selector`), `GeoAnimationSet`.
- Produces:
  - `MedicalAssetRegistry`: `LerpMode { LINEAR, CATMULLROM, CUBIC_IN_OUT }`, `SoundEffectCue(float timeS, String effectId)`, `AnimationClip.holdOnLastFrame()`, `AnimationClip.soundEffects()`, Catmull-Rom / cubic-ease `sampleTrack(...)` preserving 100% compatibility with existing linear medical/vehicle clips.
  - `WeaponAnimationGraph`:
    - `public record EvaluatedPose(Map<String, BoneMotion> boneMotions, float cameraPitchDeg, float cameraYawDeg, float cameraRollDeg, float cameraOffsetXM, float cameraOffsetYM, float cameraOffsetZM, boolean showExtraMag, List<String> triggeredSoundEffects)`
    - `public void setBaseLocomotion(String clipName, float crossfadeS)`
    - `public void triggerAction(String clipName, float crossfadeS, float speedScale)` / `public boolean isActionActive()` / `public void cancelAction(float crossfadeS)`
    - `public void triggerAdditive(String clipName, float weight01)`
    - `public EvaluatedPose stepAndEvaluate(GeoAnimationSet clips, float dtS, float adsProgress01)` (computes 3-layer composite, scales `camera` impulse by `1.0f - adsProgress01 * 0.70f`, emits sound cues whose timestamps were crossed during `dtS`, guards all floats finite).
  - Full clip suite in BOTH `ak12_2023.animation.json` and `m4a1_block2.animation.json` with *anticipation → action → overshoot/settle* Catmull-Rom curves, lively `camera` bone tracks, 2-segment arm tracks, `slot_mag_extra` during `reload_tactical`/`reload_empty`, and timed `sound_effects` (`mag_out`, `mag_in`, `bolt_rack` / `bolt_release`, `draw_rack`, `inspect_tap`, `bash_whoosh`):
    - `BaseLocomotionLayer`: `idle`, `walk_forward`, `walk_backward`, `walk_strafe_l`, `walk_strafe_r`, `walk_aiming`, `run_start`, `run_loop`, `tac_sprint_start`, `tac_sprint_loop`, `run_end`, `crouch_idle`, `prone_idle`, `crawl_loop`.
    - `ActionLayer`: `draw_first`, `draw`, `put_away`, `reload_tactical`, `reload_empty`, `mag_check`, `inspect`, `inspect_empty`, `fire_mode_switch`, `tactical_toggle`, `melee_bash`, `attach_swap`, `roll_tuck`.
    - `AdditiveLayer`: `fire`, `fire_ads`, `fire_last_round`, `dry_fire`, `ads_in`, `ads_out`, `jump_start`, `land_soft`, `land_heavy`, `wall_retract`, `cover_mount`.

- [ ] **Step 1: Write failing tests in `WeaponAnimationGraphTest.java`**
  - `catmullRomAndHoldOnLastFrameParseAndInterpolateSmoothly()` (verifies smooth non-linear Catmull-Rom midpoint differs cleanly from piecewise-linear, `hold_on_last_frame` holds final pose, and `sound_effects` fire exactly once when crossed).
  - `threeLayerCompositeBlendsLocomotionActionAndAdditiveAndDampsCameraInAds()` (verifies crossfade `0.08–0.18s`, `ActionLayer` overrides arms/mag/bolt while blending `weapon_root`, `AdditiveLayer` adds `fire` recoil cleanly, and `camera` track scales by `1 - ads * 0.70` in ADS).
  - `bothRiflesShipFullCodTaczClipSuiteWithCameraArmsAndSoundCues()` (loads BOTH `ak12_2023` and `m4a1_block2` via `WeaponAssetRegistry`, asserts all required locomotion/action/additive clips exist, include `camera` + `right_arm_root`/`right_forearm` + `left_arm_root`/`left_forearm` tracks, use non-linear `catmullrom` keyframes on action clips, show `slot_mag_extra` during tactical/empty reloads, and declare `sound_effects` cues).
- [ ] **Step 2: Run test to verify RED**
  - Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.weapon.WeaponAnimationGraphTest" --no-daemon`
  - Expected: FAIL (`WeaponAnimationGraph` not found / clips missing).
- [ ] **Step 3: Extend `MedicalAssetRegistry.java`, implement `WeaponAnimationGraph.java`, and author full CoD/TACZ keyframed `.animation.json` libraries for `ak12_2023` & `m4a1_block2`**
  - Keep AK-12 distinct from M4A1: AK-12 rock-and-lock mag swap + right-side charging handle rack on `reload_empty`/`draw_first`; M4A1 straight drop-free PMAG swap + left-thumb `bolt_catch` slap on `reload_empty` + T-handle pull on `draw_first` + opening `eject_port_flap`!
- [ ] **Step 4: Run tests to verify GREEN**
  - Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.weapon.WeaponAnimationGraphTest" --tests "com.sector0.client.medical.*" --no-daemon`
  - Expected: PASS (new animation graph + all existing medical/vehicle animations untouched).
- [ ] **Step 5: Commit Task 2**
  - `git add client/src/main/java/com/sector0/client/medical/MedicalAssetRegistry.java client/src/main/java/com/sector0/client/weapon/WeaponAnimationGraph.java assets/weapons/ak12_2023/ak12_2023.animation.json assets/weapons/m4a1_block2/m4a1_block2.animation.json client/src/test/java/com/sector0/client/weapon/WeaponAnimationGraphTest.java`
  - `git commit -m "feat(anim): add 3-layer WeaponAnimationGraph and CoD/TACZ clip libraries for AK-12 and M4A1"`

---

### Task 3: 2-Segment 1P Arms, Timed `put_away`/`draw`/`draw_first` Hotbar Queue, `Y` Inspect, `V` Melee Bash, Tac-Sprint & `camera` Bone Wiring

**Files:**
- Create: `client/src/main/java/com/sector0/client/weapon/FirstPersonArmRenderer.java`
- Modify: `client/src/main/java/com/sector0/client/weapon/WeaponClientState.java`
- Modify: `client/src/main/java/com/sector0/client/weapon/WeaponWorldRenderer.java`
- Modify: `client/src/main/java/com/sector0/client/weapon/WeaponProceduralPhysics.java:420-520`
- Modify: `client/src/main/java/com/sector0/client/mixin/MinecraftMixin.java:64-103`
- Modify: `client/src/main/java/com/sector0/client/mixin/MouseHandlerMixin.java:35-94`
- Modify: `client/src/main/java/com/sector0/client/mixin/CameraMixin.java:431-496`
- Modify: `client/src/main/java/com/sector0/client/input/Sector0Keybinds.java:195-207, 1487-1511, 2380-2710`
- Modify: `client/src/test/java/com/sector0/client/weapon/WeaponCustomizeSlotResolverTest.java:76-101`
- Test: `client/src/test/java/com/sector0/client/weapon/WeaponAnimationGraphTest.java`

**Interfaces:**
- Consumes: Task 1's `0x36 PlayerMovementEvent` / `0x3B PlayerCombatFlinch`, Task 2's `WeaponAnimationGraph.EvaluatedPose`.
- Produces:
  - `FirstPersonArmRenderer`: `solveTwoBoneArmIk(Vector3f shoulder, Vector3f targetWrist, Vector3f poleHint, float upperLenM, float lowerLenM) -> TwoBoneArmPose(Vector3f elbow, Vector3f wrist)` and `submitFirstPersonTwoSegmentArms(...)` rendering `upper_arm` (`6 px`) + `forearm` (`6 px`) with `Classic` (`4 px`) / `Slim` (`3 px`) skin UV + 2nd sleeve layer + sealed elbow/wrist end-caps.
  - `WeaponClientState`: `requestHotbarSwitch(int targetSlot, boolean holdingWeapon, boolean blockedByScreenOrGrenade) -> boolean` (`true` = deferred behind `put_away` `0.25 s`, `false` = immediate switch), `tickHotbarQueue(float dtS) -> int` (`-1` or ready slot to select), `hasPlayedDrawFirst(long weaponNonce)` / `markDrawFirstPlayed(long weaponNonce)`, `isTacSprinting()`, `cameraBonePitchDeg()/YawDeg()/RollDeg()/OffsetM()`, `applyCombatFlinch(PlayerCombatFlinch)`.
  - `WeaponProceduralPhysics`: bounded non-centrifuge roll camera (`rollCameraPitchDeg() <= +38°`, `|rollCameraRollDeg()| <= 55°` — NEVER 360°!) and step-by-step AABB wall-damped roll velocity solver `clampRollDisplacementAgainstWalls(double x, double y, double z, double dx, double dz, SolidBlockQuery world)`.
  - `Sector0Keybinds`: `Y` (`weaponInspect`), `V` (`weaponMeleeBash`, yielding on-foot `lrfPing` cleanly when holding firearm), tactical sprint trigger (sprint start / double-tap, max `4.0 s`), `0x36` emit + `5 Hz` heartbeat.

- [ ] **Step 1: Write failing unit tests in `WeaponAnimationGraphTest.java` & update `WeaponCustomizeSlotResolverTest.java`**
  - `twoBoneArmIkRespectsSegmentLengthsAndElbowBendDirection()` (checks upper/lower segment lengths preserved to `< 1e-4` and elbow bends naturally downward/outward, finite under unreachable targets).
  - `hotbarQueueHandlesRapidSwitchCancelAndOneTimeDrawFirst()` (switches `slot 1 → 2 → 3` during `put_away` without deadlock, executes `slot 3` once `0.25 s` finishes, cancels cleanly if switching back to `slot 1`, plays `draw_first` `0.65 s` once per `sector0_nonce` and fast `draw` `0.35 s` on re-equip).
  - `combatRollCameraNeverCentrifugesAndStopsAtSolidWalls()` (sweeps `rollProgress01` `0..1` for forward, lateral, and prone rolls; asserts `|rollCameraRollDeg| <= 56°`, `|rollCameraPitchDeg| <= 40°`, and `clampRollDisplacementAgainstWalls` stops cleanly before a solid wall block).
  - `weaponKeybindMatrixIncludesInspectAndMeleeWithoutUavConflict()` (updates matrix size `9 → 11` for `Y` inspect & `V` melee bash and asserts `Sector0Keybinds.shouldTriggerMeleeBashOverUavFeed(true) == true`, `(false) == false`).
- [ ] **Step 2: Run tests to verify RED**
  - Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.weapon.WeaponAnimationGraphTest" --tests "com.sector0.client.weapon.WeaponCustomizeSlotResolverTest" --no-daemon`
  - Expected: FAIL.
- [ ] **Step 3: Implement `FirstPersonArmRenderer`, `WeaponClientState` hotbar/action/flinch/tac-sprint state, `WeaponWorldRenderer` `WeaponAnimationGraph` integration + `slot_mag_extra`, `WeaponProceduralPhysics` bounded roll camera & wall clamp, `MinecraftMixin`/`MouseHandlerMixin`/`CameraMixin` hooks, and `Sector0Keybinds` `Y`/`V`/tac-sprint/`0x36`**
  - Wire `WeaponAnimationGraph` sound cues directly to `Sector0AudioEngine` foley cues (`mag_out`, `mag_in`, `bolt_rack`, `bolt_release`, etc.).
- [ ] **Step 4: Run tests to verify GREEN**
  - Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.weapon.*" --no-daemon`
  - Expected: PASS.
- [ ] **Step 5: Commit Task 3**
  - `git add client/src/main/java/com/sector0/client/weapon/FirstPersonArmRenderer.java client/src/main/java/com/sector0/client/weapon/WeaponClientState.java client/src/main/java/com/sector0/client/weapon/WeaponWorldRenderer.java client/src/main/java/com/sector0/client/weapon/WeaponProceduralPhysics.java client/src/main/java/com/sector0/client/mixin/MinecraftMixin.java client/src/main/java/com/sector0/client/mixin/MouseHandlerMixin.java client/src/main/java/com/sector0/client/mixin/CameraMixin.java client/src/main/java/com/sector0/client/input/Sector0Keybinds.java client/src/test/java/com/sector0/client/weapon/WeaponAnimationGraphTest.java client/src/test/java/com/sector0/client/weapon/WeaponCustomizeSlotResolverTest.java`
  - `git commit -m "feat(weapons): wire 2-segment 1P arms, WeaponAnimationGraph, timed hotbar swap, camera bone & bounded roll"`

---

### Task 4: 11-Bone 2-Segment `ArticulatedPlayerRenderer` (3P Body, Segmented Armor, Migrated `Sector0EquipmentLayer` & Visible 1P Body/Legs)

**Files:**
- Create: `client/src/main/java/com/sector0/client/render/ArticulatedPlayerPose.java`
- Create: `client/src/main/java/com/sector0/client/render/ArticulatedPlayerRenderer.java`
- Modify: `client/src/main/java/com/sector0/client/mixin/AvatarRendererMixin.java`
- Modify: `client/src/main/java/com/sector0/client/mixin/PlayerModelMixin.java`
- Modify: `client/src/main/java/com/sector0/client/radio/EquipmentWorldRenderer.java` (expose bone-frame helpers so 7-zone blood, 3D dressings, FPV goggles, 3P weapons, radios, grenades, UAVs render onto the 11-bone skeleton cleanly!)
- Modify: `client/src/main/java/com/sector0/client/render/Sector0ShaderConfig.java` (add `showFirstPersonBody()` / `setShowFirstPersonBody(boolean)`, persisted `"showFirstPersonBody"`, default `true`)
- Modify: `client/src/main/java/com/sector0/client/render/Sector0WorldRenderer.java` (submit visible local 1P body/legs/armor/dressings in world pass when on foot & `showFirstPersonBody()`)
- Create: `client/src/test/java/com/sector0/client/render/ArticulatedPlayerPoseTest.java`

**Interfaces:**
- Consumes: Task 1's `0x39 PlayerBodyAnimSync`, `ClientWorldState.bodyAnimState(id)`, `SolidBlockQuery`, `EquipmentWorldRenderer` equipment/blood/dressing renderers.
- Produces:
  - `ArticulatedPlayerPose`:
    - Pure record `Pose11` with transforms (`pos`, `rotX/Y/Z` in deg) for all 11 bones: `pelvis`, `torso`, `head`, `rightArmUpper`, `rightArmLower` (`elbowFlexDeg ∈ [0, 135]`), `leftArmUpper`, `leftArmLower`, `rightLegUpper`, `rightLegLower` (`kneeFlexDeg ∈ [0, 135]`), `leftLegUpper`, `leftLegLower`.
    - `public static boolean shouldUseArticulatedRenderer(boolean swimming, boolean fallFlying, boolean passenger, boolean sleeping, boolean climbing)` (returns `false` for non-combat vanilla states → clean vanilla fallback!).
    - `public static Pose11 solve(PoseInput input)` covering `Idle`, `Walk` (fwd/back/strafe), `Sprint`/`TacSprint` (`20–26°` torso lean), `Crouch` (`~65°` knee flex), `Ads` (`~22°` shoulder cant), `Holster`/`Draw`/`DrawFirst`, `Fire`, `Reload`/`MagCheck`/`Inspect`, `Limp`, `Jump`/`Fall`/`Land`, `MeleeBash`, `Prone`/`Crawl` (with `stand/crouch <-> prone` kneel-to-elbows & hand-pushup transition choreography, in-place turn leg shuffle, and `kneeTuck01` wall compression!), `Roll` (forward shoulder tuck `~115°` knee flex, side-knee roll, prone 360° roll), `Downed`.
    - `public static float resolveFirstPersonRearOffsetM(double eyeX, double eyeY, double eyeZ, float bodyYawDeg, SolidBlockQuery world)` (default `0.16 m`, shrinks smoothly to `0.02 m` when a solid wall sits behind the player's back).
  - `ArticulatedPlayerRenderer`: renders 2-segment `64×64` Classic/Slim skin + 2nd overlay layers + joint end-cap UVs, 2-segment vanilla/dyed armor (`HUMANOID`/`HUMANOID_LEGGINGS`), and full migrated `Sector0EquipmentLayer` (3P weapons, 7-zone blood, 3D medical dressings, radios, grenades, UAVs, FPV goggles); in 1P mode hides `head` and active-weapon 3P arms while keeping chest/legs/armor/bandages visible when looking down!

- [ ] **Step 1: Write failing tests in `ArticulatedPlayerPoseTest.java`**
  - `vanillaFallbackActivatesForSwimElytraClimbSleepAndPassenger()`
  - `allCombatAndLocomotionStatesProduceFiniteJointAnglesWithinAnatomicalBounds()` (sweeps all 14+ states, asserts every elbow/knee flex in `[0°, 135°]`, Sprint torso lean `>= 18°`, Crouch knee flex `>= 55°`, Roll forward knee tuck `>= 95°`, and `Crawl` alternates opposite arm & knee phase cleanly).
  - `localAndRemotePeerProduceIdenticalPoseFromBodyAnimSync()` (verifies local F5 and remote `0x39` observer inputs yield identical `Pose11` within `1e-4`).
  - `proneNarrowNicheTucksKneesWithoutWallProtrusion()` (asserts `kneeTuck01 = 1.0` increases knee flexion `>= 85°` and shortens rear body footprint by `>= 0.30 m`).
  - `firstPersonBodyHidesHeadAndActiveArmsAndClampsAgainstBackWall()` (asserts `resolveFirstPersonRearOffsetM` returns `~0.16 m` in open air and `<= 0.05 m` with a solid wall `0.25 m` behind back, and `FirstPersonVisibilityMask` disables `head` always and 3P arms when holding a weapon).
- [ ] **Step 2: Run test to verify RED**
  - Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.render.ArticulatedPlayerPoseTest" --no-daemon`
  - Expected: FAIL.
- [ ] **Step 3: Implement `ArticulatedPlayerPose`, `ArticulatedPlayerRenderer`, `Sector0ShaderConfig.showFirstPersonBody()`, `AvatarRendererMixin`/`PlayerModelMixin` routing, `EquipmentWorldRenderer` 11-bone attachment bridge, and `Sector0WorldRenderer` 1P body submission**
- [ ] **Step 4: Run tests to verify GREEN**
  - Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.render.*" --tests "com.sector0.client.weapon.*" --no-daemon`
  - Expected: PASS.
- [ ] **Step 5: Commit Task 4**
  - `git add client/src/main/java/com/sector0/client/render/ArticulatedPlayerPose.java client/src/main/java/com/sector0/client/render/ArticulatedPlayerRenderer.java client/src/main/java/com/sector0/client/render/Sector0ShaderConfig.java client/src/main/java/com/sector0/client/render/Sector0WorldRenderer.java client/src/main/java/com/sector0/client/mixin/AvatarRendererMixin.java client/src/main/java/com/sector0/client/mixin/PlayerModelMixin.java client/src/main/java/com/sector0/client/radio/EquipmentWorldRenderer.java client/src/test/java/com/sector0/client/render/ArticulatedPlayerPoseTest.java`
  - `git commit -m "feat(render): add 11-bone 2-segment ArticulatedPlayerRenderer, segmented armor & visible 1P legs/body"`

---

### Task 5: Stabilize `HumanoidRagdollSolver` — 3D Wall Collision & Zero Ground-Impact Jitter

**Files:**
- Modify: `client/src/main/java/com/sector0/client/vfx/HumanoidRagdollSolver.java:46-74, 156-485`
- Modify: `client/src/test/java/com/sector0/client/vfx/HumanoidRagdollSolverTest.java`

**Interfaces:**
- Consumes: `DetachedTurretSim.SolidBlockQuery.isSolid(int bx, int by, int bz)` & `surfaceHeightBelow(...)`.
- Produces:
  - Preserves existing `PbdSkeleton.step(float dt, SolidBlockQuery world, List<WorldObb> vehicleObbs)` API and all 6 existing tests in `HumanoidRagdollSolverTest`.
  - Upgrades `PBD_SUBSTEPS = 4`, `NODE_CLEARANCE = {0.16f, 0.17f, 0.24f, 0.13f, 0.13f, 0.14f, 0.14f}`.
  - Adds 3D sphere-vs-AABB MTV wall/ceiling collision against `world.isSolid(bx, by, bz)` on all 7 nodes + torso/limb midpoints with swept sub-step clamping along `pre -> cur`, runs horizontal wall pushout BEFORE floor support check, caps `surfaceHeightBelow` probe at `curY + 0.18` (killing wall-roof teleport!), weights grounded nodes at `invMass * 0.15` in `constrainDist`, applies XPBD split-impulse so `constrainMinDist`/`enforceBilateralSides` position deltas NEVER inject into velocity, latches `faceUp` handedness with hysteresis, enforces zero-bounce inelastic contact + Coulomb friction + `0.35 s` low-energy sleep hysteresis + all-7-node support wake check.

- [ ] **Step 1: Write failing stress tests in `HumanoidRagdollSolverTest.java`**
  - `pbdSkeletonBlocksWallPenetrationAndNeverTeleportsOntoWallRoof()`: launches a ragdoll at `14 m/s` straight into a solid vertical wall (`x >= 2`, `y in [0..4]`) over 80 ticks; asserts NO node ever enters `x > 2.0 - NODE_CLEARANCE[i] + 0.02`, NO node ever teleports onto the wall roof (`y < 2.2`), and the body settles cleanly on the floor beside the wall (`resting == true`).
  - `pbdSkeletonImpactSettlesWithoutGroundJitterOrHandednessFlip()`: drops a ragdoll from `2.5 m` with horizontal blast velocity onto flat ground; tracks per-tick kinetic energy & vertical velocity after first ground touch (`t > 0.7 s`), asserting max upward bounce velocity `< 0.15 m/s`, monotonic energy decay with zero jitter spikes, constant latched `faceUp` handedness, and `resting == true` within `4.0 s`; then removes the floor block under a foot (`N_LFOOT`) and asserts the ragdoll wakes cleanly (`resting == false`).
- [ ] **Step 2: Run tests to verify RED on current jittery/wall-clipping solver**
  - Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.vfx.HumanoidRagdollSolverTest" --no-daemon`
  - Expected: FAIL (nodes clip straight through `x >= 2` wall, bounce/jitter on ground, and only `N_PELVIS` wakes ragdoll).
- [ ] **Step 3: Implement 3D sphere-vs-AABB MTV + swept collision + XPBD split-impulse + latched handedness + sleep/wake hysteresis in `HumanoidRagdollSolver.java`**
- [ ] **Step 4: Run tests to verify GREEN (all 6 existing + 2 new tests pass)**
  - Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.vfx.HumanoidRagdollSolverTest" --no-daemon`
  - Expected: PASS.
- [ ] **Step 5: Commit Task 5**
  - `git add client/src/main/java/com/sector0/client/vfx/HumanoidRagdollSolver.java client/src/test/java/com/sector0/client/vfx/HumanoidRagdollSolverTest.java`
  - `git commit -m "fix(ragdoll): add 3D voxel wall MTV, swept collision & XPBD split-impulse for zero jitter"`

---

### Task 6: Full Regression Suite & Live GPU QA Multi-Frame Capture (`sector0-qa` MCP)

**Files:**
- Verify all Block 2 deliverables (no new files unless bugfix needed).

- [ ] **Step 1: Run full Rust verification suite**
  - `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo build --bin sector0_server`.
- [ ] **Step 2: Run full Java client verification suite**
  - `cd client; .\gradlew.bat test jar --rerun-tasks --no-daemon`.
- [ ] **Step 3: Live GPU QA via `sector0-qa` MCP (capture & inspect EVERY screenshot via `read_file`, then `qa_stop_client` + `qa_stop_server`)**
  1. 1P 2-segment arms: hipfire, ADS (`1P78`/`ACOG`/`EOTech`), tactical sprint, `reload_tactical` & `reload_empty` (3-frame sequence per rifle!), `inspect` (`Y`), `melee_bash` (`V`), and `put_away` → `draw_first` → `draw` swap sequence.
  2. 1P looking down: visible chest, legs, stepping/crouching/crawling + back against a brick wall (zero torso clipping in ADS or wall).
  3. F5 3P articulated 11-bone body (bending elbows/knees + segmented armor + equipment): Walk, Sprint, Crouch, ADS, Reload, Combat Roll (`CapsLock`), Prone Crawl (`Z` near wall & narrow corner).
  4. Ragdoll knockdown against a solid brick wall & flat floor (multi-frame sequence proving ZERO wall entry and ZERO ground jitter!).

---

### Task 7: Mandatory Fresh `Animation Quality Reviewer` Subagent Gate (§8.1)

**Files:**
- Read-only review by a **separate fresh `pro` subagent** (`Animation Quality Reviewer`) that did NOT implement Tasks 2–5.

- [ ] **Step 1: Dispatch fresh `Animation Quality Reviewer` subagent**
  - Provide: `ak12_2023.animation.json`, `m4a1_block2.animation.json`, `WeaponAnimationGraph.java`, `FirstPersonArmRenderer.java`, `ArticulatedPlayerPose.java`, `ArticulatedPlayerRenderer.java`, `HumanoidRagdollSolver.java`, `WeaponProceduralPhysics.java`, `CameraMixin.java`, the Block 2 spec (§4) & Review Focus, AND ALL live GPU keyframe screenshot paths from Task 6 (instructing the reviewer to inspect EVERY keyframe screenshot via `read_file`!).
  - Gate criteria:
    1. Curves & timings (*anticipation → action → overshoot/settle*, Catmull-Rom/cubic easing, lively `camera` bone secondary motion — zero robotic linearity).
    2. 1P/3P anatomical integrity (zero elbow/knee seam gaps, 1P↔3P action sync, zero wall/torso/armor clipping, zero ragdoll jitter/wall entry).
    3. Verdict: `APPROVED` or actionable Critical/Important findings.
- [ ] **Step 2: If any Critical/Important findings are raised, execute ONE TDD fix pass + re-verify live GPU screenshots and full test suite before closing Block 2!**
