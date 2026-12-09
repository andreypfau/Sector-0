# Sector-0 Block 8 Overhaul Design Spec (Blocks 8A, 8B, 8C)

**Branch:** `feat/weapons-overhaul-block7-unified-body-parkour` (**NEVER merge into `main`** until user explicitly requests).
**Goal:** Resolve all 12 playtest findings across 3 cohesive blocks (**8A** Body/Prone/Parkour/Armored NPCs → **8B** Combat Acoustics/EFX Reverb/Weapon Reload & Draw/Holster → **8C** Unified 1P=3P Consumables/Syringes/Grenades & Inventory Tactical Gear UI), verifying every block with unit tests, independent code review, and dual-client 1280×720 live GPU QA before final commit and server restart.

---

## Global Constraints
- Never merge into `main`; commit explicitly staged files only (never `git add -A`, preserve pre-existing untracked `weapon_*_patch.json` and `sounds/crew/*`).
- Rust: zero `unwrap()`/`expect()`/`panic!()` outside `#[cfg(test)]`; `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test --workspace` green.
- Java: Minecraft 26.4 Fabric (Java 25); `./gradlew test build` green; deploy built jar to `%APPDATA%\.minecraft\mods\sector0-client-0.1.0.jar`.
- Audio: all new/replaced SFX generated via ElevenLabs (`creative_generate_speech` / sound-effects or `ffmpeg` post-processing to mono 44.1 kHz Ogg Vorbis, peak -2..-3 dB, zero procedural beeps).
- Visual QA: every visual fix verified via real dual-client GPU screenshots (`QaAlpha` 1P + `QaBravo` 3P).

---

## Block 8A — Body Biomechanics, Prone/Lateral Roll, 144 Hz World-IK Parkour & Armored NPCs

### 8A.1 Standing/Running Arm Abduction & Torso Turn-In-Place
- **Root cause:** `ArticulatedPlayerPose.java` inverted `rotZDeg` sign (`rArmUZ = -4°`, `lArmUZ = +4°`), pulling arms inward into torso/vest; standing camera turn rotated head+arms while `bodyRot` stayed stationary, driving the arm through the chest.
- **Design:**
  - Flip idle & walk/sprint arm abduction to outward positive/negative (`right rotZDeg > 0`, `left rotZDeg < 0`), adding extra clearance when wearing bulky chest armor (`vest_6b45` / `vest_jpc_avs`): idle unarmed `+9° / -9°` (`+13° / -13°` with vest), sprint unarmed `+11° / -11°` (`+15° / -15°` with vest).
  - Add per-entity smooth **Turn-In-Place (`BODY_YAW_STATE`)** on client renderer (`ArticulatedPlayerRenderer`): head rotates freely within deadzone (`±38°` unarmed, `±18°` holding firearm or ADS); when `|headYaw - smoothBodyYaw|` exceeds deadzone (or player moves), smoothly rotate torso toward `headYaw` (`240–360°/s`) with a subtle foot-shuffle step so arms/rifle never intersect the torso.

### 8A.2 Zero Z-Fighting at Elbow & Knee Joints
- **Root cause:** `ArticulatedPlayerRenderer.emitSeg()` draws upper and lower limb boxes with identical X/Z cross-section (`armHalfW`, `armHalfD`, `legHalfW`, `legHalfD`) overlapping by `JOINT_OVERLAP_M = 0.036 m`, creating coplanar faces that flicker when bent.
- **Design:** Inset lower limb segments (forearms & shins) by `LOWER_SEG_INSET_M = 0.0022f` (`2.2 mm` — invisible visually, breaks coplanar depth conflict completely across base skin, 2nd-layer sleeves/pants, and segmented vanilla armor).

### 8A.3 1P Left-Hand Rifle Handguard Clearance
- **Root cause:** `WeaponWorldRenderer.java` (`baseLeftFist`) offsets left wrist only `(-0.002, -0.022, +0.014)` from `hand_left_ik`, burying the left forearm inside the left side of the handguard/receiver.
- **Design:** Shift `baseLeftFist` downward and slightly outboard (`x - 0.024f`, `y - 0.044f`, `z + 0.018f` for bare handguard; `x - 0.018f`, `y - 0.034f`, `z + 0.012f` with vertical grip) and bias the left elbow pole outward-downward so the palm cradles cleanly beneath the handguard with zero mesh penetration in hipfire and ADS.

### 8A.4 Clean 1P Combat Roll Body Visibility
- **Root cause:** `ArticulatedPlayerPose.resolveUnifiedFirstPersonMask` hid torso on roll peak (`hideTorsoDuringRollPeak`) while leaving `renderLegs = true`, showing disembodied floating legs under an empty chest.
- **Design:** During `isRolling()` in 1P: when `hideTorsoDuringRollPeak` is true (inverted peak of forward/backward somersault), hide torso AND legs together (keeping hands/ground cues clean) instead of showing floating legs through an invisible torso; during lateral prone barrel roll, keep camera aligned along the prone head roll axis so body/legs stay anatomically connected behind the shoulders.

### 8A.5 Grounded Prone, Side-Splayed Low-Crawl Legs & Lateral Prone Barrel Roll
- **Root causes:**
  - Levitation: `pY = -0.58f` (`0.17 m` pelvis height) + `pRX = 86°` + `torRX = -8°` floated chest ~18 cm above ground.
  - Heels sticking straight up: `baseKnee + rCrawlKnee` bent knees backward under `pRX = 86°`, pointing shins vertically into the sky.
- **Design:**
  - Lower prone pelvis to `pY = -0.645f` (`0.105 m` above ground) with `pRX = 89.5°` and `torRX = -3.5°` (flat chest/belly contact on grass, head lifted cleanly `-62°`).
  - Replace upward knee kick during prone/crawl with authentic **commando side-splay low-crawl**: externally rotate hips (`rotY = ±26°..±44°`, `rotZ = ±18°..±34°`) and flex knees modestly (`14°..38°` alternating) so thighs, knees, and boots push laterally *flat along the ground* (never pointing vertical heels into the air; keep narrow-niche rear wall tuck intact).
  - **Prone lateral barrel roll (360° side-over-side, landing prone):**
    - Track recent mouse horizontal yaw impulse (`recentYawVelDegPerSec` over ~220 ms window) with fallback to `A` (left) / `D` (right) strafe keys (defaulting right if dead-center).
    - Pressing Roll while `PlayerStance::Prone` triggers a smooth lateral barrel roll (`0.68 s`) strictly sideways along the player's local `±X` axis (perpendicular to camera yaw), rolling 360° over shoulder → back → opposite shoulder → belly prone, with synced 1P camera barrel-roll tilt and 3P lateral displacement (`rollDirX = ±1, rollDirZ = 0`), remaining strictly in `PlayerStance::Prone` on completion.

### 8A.6 144 Hz Smooth Parkour & World-Anchored 2-Bone Hand IK on Block Edges
- **Root causes:**
  - `ParkourController.step()` only ran on 20 Hz client ticks (`0.05 s` jumps), causing choppy 20 FPS body & animation stepping.
  - Hands used static body-relative bone angles instead of world coordinates, making hands float in mid-air as the body rose/vaulted.
- **Design:**
  - Add monotonic render-frame clock (`stepRenderFrame(nowNs)` / `renderProgress01(nowNs)` + `evaluatePositionAt(progress01)`) on `ParkourController`, updating camera/body pose at 144+ FPS (matching `GearClientState` and locomotion smoothness), AND smoothing `LocalPlayer` render position (`xo/yo/zo` continuity) + 144 Hz remote interpolation for `MANTLE_1B`/`VAULT_1B`/`CLIMB_2B`.
  - Compute exact world-space **block-edge hand anchors** (`ledgeLeftHandWorld`, `ledgeRightHandWorld`) right on the top front rim of the probed obstacle (`Y = ledgeTopY + 0.025`, spaced `±0.24 m` laterally along the ledge face, inset `0.06 m` onto the block top).
  - In `ArticulatedPlayerRenderer`, while `MANTLE_1B` (`p ∈ [0.06, 0.78]`), `VAULT_1B` (`p ∈ [0.08, 0.72]`), or `CLIMB_2B` (`p ∈ [0.05, 0.78]`) is active (both 1P & 3P!), transform the live world hand anchors into the moving entity/skeleton frame and solve exact **2-bone Arm IK** from the live moving shoulder sockets directly onto the block top edge (with smooth grab-in & push-off blend), so palms stay physically planted on the block while the torso/legs pull up or swing over! For remote 3P peers, cache the probed block-edge anchors on parkour start via the shared client world voxel query (`ParkourController.probeGrounded` / `probeAirborneClimb2B` around remote entity pos + yaw), guaranteeing zero extra packet bytes and exact block-edge lock.

### 8A.7 Armored NPC Spawning (`/s0 npc [preset]`)
- **Design:**
  - Extend `/s0 npc` in `crates/sector0_server/src/commands.rs` with tab-completed presets:
    - `/s0 npc` or `/s0 npc none` (unarmored, existing default)
    - `/s0 npc helmet` (`6B47` helmet only)
    - `/s0 npc light` (`Ops-Core FAST` + `JPC/AVS` + front/back `UHMWPE` Class 3 plates)
    - `/s0 npc medium` (`6B47` + `6B45` + front/back `Ceramic` Class 4 plates)
    - `/s0 npc heavy` (`6B47` + `6B45` + front/back `Steel BR5` Class 5 plates)
  - Populate `RagdollNpc.armor` (`ArmorLoadout`) via real `GearCatalog` specs so bullets, shrapnel, ricochets, and plate penetration work identically to players (`evaluate_armored_hit`).
  - Keep `PROTOCOL_VERSION = 2` (lockstep dev branch deploys matching Blocks 4–7) and add two compact fixed-size visual gear ID bytes (`u8 helmet_visual_id`, `u8 vest_visual_id`: `0=none, 1=6b47/6b45, 2=fast/jpc`) to `RagdollNpcEntry` (`0x0D`) in Rust & Java codecs + unit tests.
  - Render matching 3D Blockbench helmet (`6B47`/`Ops-Core FAST`) and plate carrier (`6B45`/`JPC`) directly on armored NPCs' `HEAD` and `TORSO` matrices (both upright and ragdolled!).

---

## Block 8B — Realistic Gunfire, OpenAL EFX Indoor Room Reverb, Distance Audio, Surface Crawl SFX & Weapon Reload/Draw/Holster Overhaul

### 8B.1 Punchy Rifle Gunfire, OpenAL EFX Indoor Room Reverb & Distance Acoustics
- **Gunfire samples (ElevenLabs):** Regenerate `ak12_shot_near_{1..4}`, `ak12_shot_mid_{1..4}`, `ak12_shot_far_{1..4}`, `m4a1_shot_near_{1..4}`, `m4a1_shot_mid_{1..4}`, `m4a1_shot_far_{1..4}` with sharp, explosive, ripping supersonic muzzle crack (distinct 5.45×39 AK-12 bark vs 5.56×45 M4A1 sharp snap; close crack → mid punch → far booming crack/tail). Relax helmet low-pass slightly on the shooter's own un-suppressed shots so helmets subtly muffle ambience without turning your own rifle into a muffled popgun.
- **Real-Time OpenAL EFX Room Reverb (`ChannelMixin` + `SoundEngineMixin` + `RoomAcousticsSolver`):**
  - Build a lightweight 12-ray voxel room acoustics probe (`RoomAcousticsSolver`, updated ~6 Hz at **listener** position + lightweight enclosure lookup at sound origin) estimating: `enclosure01` (0 = open sky, 1 = fully enclosed room/tunnel), `roomSizeM` (mean ray distance → decay time `0.35 s` tiny room .. `2.4 s` concrete hangar), and `reflectivity01` (stone/concrete/metal = bright slapback echo vs wood/dirt/wool = damped).
  - **Builder Call (Single Shared EFX Slot):** Wire 1 shared OpenAL EFX Auxiliary Effect Slot (`AL_EFFECT_EAXREVERB`, graceful no-op if `ALC_EXT_EFX` unavailable) in `ChannelMixin`/`SoundEngineMixin`, smoothly updated strictly from the **listener's** room parameters (never overwritten per-sound so playing reverb tails never warp!). Per-source wet send gain (`AL_AUXILIARY_SEND_FILTER`) is weighted by listener+source enclosure & distance across **gunshots, grenades, explosions, reloads, impacts, and combat sounds**. When EFX indoor reverb is active for an indoor listener, suppress the redundant static `WEAPON_SHOT_TAIL_INDOOR` clip; keep `WEAPON_SHOT_TAIL_INDOOR` as fallback when an outdoor listener hears a remote indoor shot or when EFX is absent. Add distance-based HF air absorption + speed-of-sound delay for distant gunfire/blasts.
- **Varied Surface-Dependent Crawl Foley (ElevenLabs):**
  - Expand `resolveCrawlSurfaceSound()` from 3 single clips to 6 surface families (`grass`, `dirt`, `stone`, `wood`, `metal`, `sand_snow`) with **3 distinct ElevenLabs variants each** (18 crisp `.ogg` clips), randomized without consecutive repeats + synced to left/right crawl stroke phase.

### 8B.2 Weapon Reload (4 s, Zero Hand Jitter) & Draw/Holster (No Teleports, 2× Draw, 1.5× Holster)
- **Reload timing & smooth IK:**
  - Update `assets/weapons/weapons_catalog.json` reload durations to ~4.0 s: AK-12 (`reload_tactical_s: 3.75`, `reload_dry_s: 4.25`), M4A1 (`reload_tactical_s: 3.65`, `reload_dry_s: 4.10`).
  - Smooth left-hand reload IK target transitions (eliminate frame-to-frame jitter from abrupt `leftHandBlend` / discrete bone jumps in `WeaponWorldRenderer` & re-timed smooth keyframes in `ak12_2023.animation.json` / `m4a1_block2.animation.json`, matching 4 s cadence for mag-out → reach pouch → insert → rock/seat → bolt rack/release).
- **Draw / Put-Away (zero teleport + exact requested speeds):**
  - `WeaponClientState`: double draw durations (`DRAW_DURATION_S = 0.70f`, `DRAW_FIRST_DURATION_S = 1.30f`) and +50% put-away (`PUT_AWAY_DURATION_S = 0.38f`), matching server `draw_lockout_s` in `weapon_plugin.rs`.
  - Fix holstering teleport: keep `PUT_AWAY` clamped at its final lowered pose until the hotbar slot actually swaps (do NOT call `clearActionAnimInternal()` before `setSelectedSlot`), and start `EQUIP` / `DRAW_FIRST` with `fadeInS = 0.0f` from the stowed off-screen pose (never blending from upright `idle` down to stowed and back up!).
  - **Builder Call (Non-Firearm Items):** Keep instant vanilla hotbar slot responsiveness for non-firearm items (zero input delay when swapping to bandages/grenades) and add smooth visual draw/stow easing in `ArticulatedPlayerRenderer`/`EquipmentWorldRenderer` on slot changes so items smoothly raise into view without frame-0 popping.

---

## Block 8C — Unified 1P=3P Food/Drink, Syringes & Grenades + Inventory Screen Tactical Gear Integration

### 8C.1 Unified 1P=3P Food/Drink, Syringes & Grenades (Animations + Placement + Sounds)
- **Root cause:** Block 7's `unified1P` path bypassed `EquipmentWorldRenderer.submitFirstPersonProvision` / `submitFirstPersonSyringeInject` / `submitFirstPersonGrenadeHand` and delegated to `HeldItemPoseLibrary` + `submitThirdPersonArticulatedHeldItems`, which lacked phase progression, two-handed opening, mouth targeting, syringe needle alignment/jab, grenade pin-pull/windup, and 3P network sync for grenade cook/throw.
- **Design:**
  - **Food & Drink (1P = 3P identical choreography):** Pass `ProvisionLoopController` phase (`OPENING` / `CONSUMING` / `CLOSING`) & smooth 144 Hz `phaseProgress01` into `HeldItemPoseLibrary` & `submitThirdPersonArticulatedHeldItems`, and extend `PeerMedicalVisualSync` (`0x2B`) + `ProvisionConsumeAction` (`0x2A`) with a compact `u8 phase_tag` (`0=none, 1=open, 2=consume, 3=close`) so 3P peers render the exact same opening → mouth-consuming → closing sequence:
    - `OPENING`: left hand reaches across to right hand and physically twists cap / pops pull-tab / tears MRE pouch / pries can lid (driving item bones `cap`/`tab`/`lid`/`wrapper`!).
    - `CONSUMING`: right hand (or left spoon hand for MRE/tushonka) brings item **dead-center to the mouth (`X ≈ 0`)** with head tilt & rhythmic sip/bite/spoon motion (zero off-to-the-side offset!).
    - `CLOSING`: left hand closes cap/folds pouch and lowers smoothly.
    - Audition & upgrade food/drink opening, chewing, sipping, and swallowing SFX via ElevenLabs (`med.fx.*`).
  - **Syringes / Auto-injectors (1P = 3P identical choreography):**
    - Fix syringe in-hand grip transform (`submitThirdPersonArticulatedHeldItems`) so barrel aligns naturally along the thumb-forefinger grip with needle pointing cleanly toward the injection site (never sideways or floating).
    - Wire `FirstPersonUseAnimController` 4-phase progression (`0..0.24` left hand pops safety cap & holds left forearm forward → `0.24..0.38` decisive jab into forearm/shoulder → `0.38..0.82` steady thumb plunger press + `computeSyringeInjectBoneMotions` fluid drain → `0.82..1.0` crisp withdrawal) on BOTH 1P articulated body AND 3P peers (via smooth `PeerMedicalVisualSync` elapsed timer) + crisp ElevenLabs cap-pop / plunge / hiss audio.
  - **Grenades (1P = 3P identical choreography + 3P sync):**
    - Add `BODY_ACTION_GRENADE_PIN` (24), `BODY_ACTION_GRENADE_COOK` (25), and `BODY_ACTION_GRENADE_WINDUP_UNDERHAND` (26) to `PlayerBodyAnimSync` (`0x39`, updating `MAX_BODY_ACTION_KIND` & `PlayerMovementEvent` triggers) so remote 3P players visibly see pin-pull, overhand cook windup, underhand scoop windup, and follow-through!
    - Drive real `pin_ring` and `spoon` bone motions in `submitThirdPersonArticulatedHeldItems`:
      - `PIN_PULLING`: left hand grips the pin ring on the grenade in front of chest and visibly pulls the ring outward/left with metallic `grenade.pin_pull` SFX.
      - `PIN_HELD` / `COOKING` / `THROW_WINDUP`: right arm sweeps far back & up behind the shoulder (classic infantry overhand windup, or low scoop for Shift-underhand) with torso coiling back and left arm pointing downrange, snapping through on `THROW_FOLLOW_THROUGH` in BOTH 1P AND 3P!

### 8C.2 Move Tactical Gear (`G`/`П`) Into Minecraft Inventory Armor Slots
- **Design:**
  - Retire the standalone `G`/`П` `PlateCarrierScreen` hotkey (remove keybind registration; all gear management now lives natively inside the `E` Inventory screen).
  - Add `InventoryScreenMixin` + `AbstractContainerScreenMixin` + `CreativeModeInventoryScreenMixin` (registered in `sector0.mixins.json`) integrating Sector-0 Tactical Gear directly into the **4 vanilla armor slots** + **5th Backpack slot** right inside the standard `E` Inventory screen (and Creative survival-inventory tab):
    - **Slot 1 (Head armor slot):** Шлем (`6Б47` / `Ops-Core FAST`) + durability bar + hover tooltip. **Builder Call (`fpv_goggles`):** Keep `fpv_goggles` seamlessly equippable in Slot 1 too (mutually exclusive with ballistic helmets) so FPV piloting never breaks!
    - **Slot 2 (Chest armor slot):** Бронежилет (`6Б45` / `JPC/AVS`) + durability bar.
    - **Slot 3 (Legs armor slot):** Передняя бронеплита (active when vest worn; shows plate icon, class & durability %).
    - **Slot 4 (Feet armor slot):** Задняя бронеплита (active when vest worn; shows plate icon, class & durability %).
    - **Slot 5 (compact tactical slot beside player preview / offhand row):** Рюкзак (`Штурмовой` / `Тактический` / `6Ш118`) with quick click-to-equip/unequip.
    - **Compact Tactical Bar inside Inventory frame:** Total gear weight (`кг`), `ПНВ [K]` toggle button (when helmet equipped), and `Открыть рюкзак [B]` button (when backpack equipped).
  - **Builder Call (Cursor/Shift-Click & Screen Lifecycle):**
    - Extend `gear_plugin.rs` `GearActionRequest` so `param_a = 255` consumes/swaps directly from server `PlayerHolders.cursor` (supporting Survival cursor click + Creative-tab cursor equip cleanly even when all 36 main slots are full!), while `param_a < 36` continues working for Shift-click equip directly from main inventory slots.
    - Keep the Inventory screen **open** when clicking slots (showing a crisp live equip progress bar on the active slot + live 3D player preview right inside Inventory!) so players can equip Helmet + Vest + Front/Back Plates cleanly in one visit without reopening `E` 4 times; closing `E` mid-action seamlessly shows the ongoing 144 Hz 1P animation.
    - Block manual vanilla Minecraft armor placement in the 4 Inventory armor slots AND block hotbar right-click quick-equip of vanilla armor (while keeping command-based armor untouched for QA verification).
