# Block 8 Full Playtest Overhaul Implementation Plan (8A → 8B → 8C)

> **For agentic workers:** Native execution with parallel subagents (audio generation, independent `pro` code review, and dual-client 1280×720 live GPU QA).

**Goal:** Deliver all 12 approved playtest overhaul fixes across Blocks 8A, 8B, and 8C on branch `feat/weapons-overhaul-block7-unified-body-parkour` (**NEVER merge into `main`**).

**Architecture:** Three sequential verified blocks: **8A** fixes articulated body biomechanics, prone/lateral roll, 144 Hz world-IK parkour, and armored NPCs; **8B** upgrades rifle acoustics, real-time OpenAL EFX room reverb, surface-varied crawl audio, 4 s smooth reloads, and non-teleporting slower draw/holster; **8C** brings rich two-handed 1P=3P food/drink, syringe, and grenade choreography + moves tactical gear (`G`/`П`) directly into the Inventory screen armor slots.

**Tech Stack:** Rust (Bevy ECS / `sector0_server` / `sector0_protocol`), Java 25 (Minecraft 26.4 Fabric client, Mixins, JOML, LWJGL OpenAL EFX), ElevenLabs audio synthesis + `ffmpeg` Ogg Vorbis normalization.

**Spec:** `docs/superpowers/specs/2026-12-09-block8-overhaul-design.md`

## Global Constraints
- Stay strictly on `feat/weapons-overhaul-block7-unified-body-parkour`; NEVER merge into `main`; NEVER `git add -A`.
- Rust: zero `unwrap()`/`expect()`/`panic!()` outside `#[cfg(test)]`; `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test --workspace` green.
- Java: `./gradlew test build` green; copy jar to `%APPDATA%\.minecraft\mods\sector0-client-0.1.0.jar`.
- Keep `PROTOCOL_VERSION = 2` (lockstep dev deploys); update both Rust and Java codec golden tests.

## Review Focus
1. **Turn-in-place vs movement/prone/roll:** Stationary torso deadzone must yield immediately when walking, sprinting, prone, rolling, or parkouring so locomotion yaw never lags or fights vanilla `bodyRot`.
2. **Elbow/knee inset:** `LOWER_SEG_INSET_M = 0.0022f` must apply consistently to base skin, 2nd-layer sleeves/pants, AND vanilla segmented armor without creating visible gaps at straight 0° elbows.
3. **OpenAL EFX graceful degradation:** If `ALC_EXT_EFX` is missing or `alGenAuxiliaryEffectSlots` fails on a driver, `ChannelMixin` and `SoundEngineMixin` must silently no-op and fall back to baked `WEAPON_SHOT_TAIL_INDOOR` with zero OpenAL errors or crashes.
4. **Inventory cursor & Creative gear equip:** `GearActionRequest` with `param_a = 255` must validate cursor item identity on server, reject concurrent timed actions cleanly without deleting cursor items, and preserve `fpv_goggles` in Slot 1 (`HEAD_ARMOR_SLOT = 39`).
5. **Non-teleporting hotbar switches:** Switching fast across multiple slots during `PUT_AWAY` or `DRAW` must never leave `actionAnim` stuck in `PUT_AWAY` or snap upright for 1 frame between slot changes.

---

### Task 1 (Parallel Audio): ElevenLabs Rifle Gunfire, 6-Surface Crawl, Food/Syringe/Grenade SFX
- **Files (assets only):**
  - Overwrite: `weapon/{ak12,m4a1}_shot_{near,mid,far}_{1..4}.ogg`, `med/fx/{canteen_open,can_pop,mre_tear,drink_sip,eat_bite,syringe_inject}.ogg`, `grenade/pin_pull.ogg`
  - Create: `player/crawl_{grass,dirt,stone,wood,metal,sand}_{1..3}.ogg`, `med/fx/{drink_sip_2,eat_bite_2,syringe_cap_pop}.ogg`
- **Verification:** Auditioned via `read_file` / ffprobe, mono 44.1 kHz Ogg Vorbis, crisp transients, no clipping, no dead silence padding.

### Task 2 (8A.1–8A.5): Articulated Body Abduction, Turn-In-Place, Zero Elbow Z-Fighting, 1P Left Hand, Clean Roll & Grounded Side-Splay Prone + Lateral Prone Roll
- **Files:**
  - Modify: `client/src/main/java/com/sector0/client/render/ArticulatedPlayerPose.java`
  - Modify: `client/src/main/java/com/sector0/client/render/ArticulatedPlayerRenderer.java`
  - Modify: `client/src/main/java/com/sector0/client/weapon/WeaponWorldRenderer.java`
  - Modify: `client/src/main/java/com/sector0/client/input/Sector0Keybinds.java`
  - Modify: `client/src/main/java/com/sector0/client/weapon/WeaponProceduralPhysics.java`
  - Modify: `crates/sector0_server/src/weapon_plugin.rs`
  - Test: `client/src/test/java/com/sector0/client/render/ArticulatedPlayerPoseTest.java`
- **Key Interfaces:**
  - `ArticulatedPlayerPose.PoseInput` + `ArticulatedPlayerPose.solve`: outward `rArmUZ > 0` / `lArmUZ < 0`, grounded `pY = -0.645f`, side-splayed prone thighs/shins (`rotY`/`rotZ`), clean 1P roll mask (`renderTorso = !hide`, `renderLegs = !hide` at somersault peak).
  - `ArticulatedPlayerRenderer`: `LOWER_SEG_INSET_M = 0.0022f` on lower arm/leg `emitSeg`; per-entity `TurnInPlaceState` (`±38°` unarmed / `±18°` firearm deadzone + smooth turn + subtle foot shuffle).
  - `Sector0Keybinds`: track horizontal yaw impulse (`recentYawVelDegPerSec`) with `A`/`D` fallback for lateral prone roll direction (`rollDirX = ±1, rollDirZ = 0`), remaining `PlayerStance::Prone`.

### Task 3 (8A.6): 144 Hz Smooth Parkour & World-Anchored 2-Bone Hand IK on Block Edges
- **Files:**
  - Modify: `client/src/main/java/com/sector0/client/input/ParkourController.java`
  - Modify: `client/src/main/java/com/sector0/client/Sector0ClientMod.java`
  - Modify: `client/src/main/java/com/sector0/client/mixin/GameRendererMixin.java`
  - Modify: `client/src/main/java/com/sector0/client/render/ArticulatedPlayerRenderer.java`
  - Test: `client/src/test/java/com/sector0/client/input/ParkourControllerTest.java`
- **Key Interfaces:**
  - `ParkourController.stepRenderFrame(long nowNs)`, `renderProgress01()`, `evaluateWorldPosition(float p)`, `copyLedgeHandAnchorsWorld(Vector3f leftOut, Vector3f rightOut)`.
  - `ArticulatedPlayerRenderer`: solves 2-bone Arm IK from live moving shoulder sockets directly onto world-locked block-edge hand anchors for local 1P/3P and probed remote 3P peers.

### Task 4 (8A.7): Armored NPC Spawning (`/s0 npc [none|helmet|light|medium|heavy]`) + 3D NPC Gear Rendering
- **Files:**
  - Modify: `crates/sector0_protocol/src/messages.rs`, `crates/sector0_protocol/src/codec.rs`
  - Modify: `crates/sector0_server/src/npc_plugin.rs`, `crates/sector0_server/src/commands.rs`
  - Modify: `client/src/main/java/com/sector0/client/protocol/Sector0Messages.java`, `Sector0Codec.java`
  - Modify: `client/src/main/java/com/sector0/client/state/ClientWorldState.java`
  - Modify: `client/src/main/java/com/sector0/client/vfx/RagdollNpcManager.java`, `client/src/main/java/com/sector0/client/gear/GearWorldRenderer.java`
  - Test: `crates/sector0_protocol/src/codec.rs`, `crates/sector0_server/src/npc_plugin.rs`, `client/src/test/java/com/sector0/client/protocol/Sector0CodecTest.java`
- **Key Interfaces:**
  - `RagdollNpcEntry`: `helmet_visual_id: u8`, `vest_visual_id: u8` (`0=none, 1=6b47/6b45, 2=fast/jpc`).
  - `npc_plugin::NpcArmorPreset` (`None`, `Helmet`, `Light`, `Medium`, `Heavy`) populating real `ArmorLoadout` + visual IDs.

### Task 5 (8B.1): Real-Time OpenAL EFX Room Reverb, Distance Acoustics & 6-Surface Crawl Audio
- **Files:**
  - Create: `client/src/main/java/com/sector0/client/audio/RoomAcousticsSolver.java`
  - Modify: `client/src/main/java/com/sector0/client/mixin/ChannelMixin.java`, `SoundEngineMixin.java`
  - Modify: `client/src/main/java/com/sector0/client/audio/Sector0AudioEngine.java`
  - Modify: `client/src/main/java/com/sector0/client/Sector0ClientMod.java`
  - Modify: `client/src/main/resources/assets/sector0/sounds.json`
  - Test: `client/src/test/java/com/sector0/client/audio/SmallArmsAcousticsTest.java`
- **Key Interfaces:**
  - `RoomAcousticsSolver.probeRoom(double x, double y, double z, SolidBlockQuery, BlockMaterialQuery) -> RoomAcoustics(enclosure01, roomSizeM, reflectivity01, decayTimeS)`.
  - `ChannelMixin` `ReverbSendAccess`: shared `AL_EFFECT_EAXREVERB` slot + per-source `AL_AUXILIARY_SEND_FILTER`.

### Task 6 (8B.2): 4 s Smooth Reload (Zero Hand Jitter) & Non-Teleporting 2× Draw / 1.5× Holster
- **Files:**
  - Modify: `assets/weapons/weapons_catalog.json`
  - Modify: `assets/weapons/ak12_2023/ak12_2023.animation.json`, `assets/weapons/m4a1_block2/m4a1_block2.animation.json`
  - Modify: `client/src/main/java/com/sector0/client/weapon/WeaponClientState.java`, `WeaponAnimationGraph.java`, `WeaponWorldRenderer.java`
  - Modify: `client/src/main/java/com/sector0/client/Sector0ClientMod.java`, `client/src/main/java/com/sector0/client/render/ArticulatedPlayerRenderer.java`
  - Modify: `crates/sector0_server/src/weapon_plugin.rs`
  - Test: `client/src/test/java/com/sector0/client/weapon/WeaponClientStateTest.java` (or existing weapon test suite)

### Task 7 (8C.1): Unified 1P=3P Food/Drink, Syringes & Grenades (Two-Handed Opening, Mouth Target, Needle Jab, Pin Pull, Throw Windup + 3P Sync)
- **Files:**
  - Modify: `crates/sector0_protocol/src/messages.rs`, `codec.rs`
  - Modify: `crates/sector0_server/src/weapon_plugin.rs`, `medical_plugin.rs`, `uav_plugin.rs` (or grenade handler)
  - Modify: `client/src/main/java/com/sector0/client/protocol/Sector0Messages.java`, `Sector0Codec.java`
  - Modify: `client/src/main/java/com/sector0/client/render/HeldItemPoseLibrary.java`, `ArticulatedPlayerRenderer.java`
  - Modify: `client/src/main/java/com/sector0/client/radio/EquipmentWorldRenderer.java`
  - Modify: `client/src/main/java/com/sector0/client/input/Sector0Keybinds.java`, `client/src/main/java/com/sector0/client/audio/MedicalAudioController.java`
  - Test: `client/src/test/java/com/sector0/client/render/ArticulatedPlayerPoseTest.java`, `Sector0CodecTest.java`

### Task 8 (8C.2): Move Tactical Gear (`G`/`П`) Into Minecraft Inventory Armor Slots
- **Files:**
  - Create: `client/src/main/java/com/sector0/client/gear/InventoryTacticalGearOverlay.java`
  - Create: `client/src/main/java/com/sector0/client/mixin/InventoryScreenMixin.java`
  - Create: `client/src/main/java/com/sector0/client/mixin/AbstractContainerScreenMixin.java`
  - Create: `client/src/main/java/com/sector0/client/mixin/CreativeModeInventoryScreenMixin.java`
  - Modify: `client/src/main/resources/sector0.mixins.json`
  - Modify: `client/src/main/java/com/sector0/client/input/Sector0Keybinds.java`, `MinecraftMixin.java`
  - Modify: `crates/sector0_server/src/gear_plugin.rs`
  - Test: `crates/sector0_server/src/gear_plugin.rs`, Java unit tests for slot hit-testing & item routing.

### Task 9: Full Build, Unit Tests, Independent `pro` Code Review & Dual-Client 1280×720 Live GPU QA
- Run `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `./gradlew test build`.
- Dispatch fresh `pro` code reviewer on full diff from `9f4d208`.
- Dispatch dual-client live GPU QA (`QaAlpha` 1P + `QaBravo` 3P) covering every visual & functional fix across 8A/8B/8C, visually inspecting every screenshot ourselves via `read_file`.

### Task 10: Explicit Git Commit on Feature Branch, Deploy Client Jar & Restart Local Server
- Explicitly stage ONLY our modified/new files (preserve pre-existing untracked files), commit cleanly on `feat/weapons-overhaul-block7-unified-body-parkour` (**NEVER merge into `main`**).
- Copy built jar to `%APPDATA%\.minecraft\mods\sector0-client-0.1.0.jar` and verify SHA-256 match.
- Restart `sector0_server.exe` daemon (`MCRS_WORLD_PRESET=flat`, `MCRS_LAN_ANNOUNCE=false`, port `25565`).
