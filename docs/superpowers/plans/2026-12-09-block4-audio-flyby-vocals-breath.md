# Block 4 Implementation Plan — Multi-Layered Audio, Flyby Tinnitus, 3D Russian Vocals & Cold-Breath/Dust Immersion

**Spec Reference:** [2026-12-09-weapons-animations-immersion-overhaul-design.md](../specs/2026-12-09-weapons-animations-immersion-overhaul-design.md) (§6, §1.5 `0x3A`)  
**Branch Target:** `feat/weapons-overhaul-block4` (branched from approved `feat/weapons-overhaul-block3`, NEVER merged to `main` until user approval).

---

## Core Non-Negotiable Constraints
1. **Protocol `0x3A PlayerVocalEventMsg` (S→C):** strict Rust ↔ Java lockstep parity with cross-language golden hex vectors (`wire_roundtrip.rs`, `Sector0CodecTest.java`); `0x37` clientbound stays untouched (`WeaponHitFeedback`).
2. **Russian / natural vocalizations (`AGENTS.md`):** all 6 vocal pools use realistic Russian/neutral breaths, gasps, grunts, and groans with 3D spatial attenuation (`18 m`) + voxel occlusion (`Sector0AudioEngine.evaluateWallOcclusion`), never foreign/mixed voice packs.
3. **OpenAL EFX Low-Pass Integration:** `SoundEngineMixin` combines drug low-pass (`MedicalAudioController`) + acoustic tinnitus/ear-flinch low-pass (`AL_LOWPASS_GAINHF -> 0.28` smooth recovery) cleanly via `Math.min`, leaving `MASTER`, `UI`, and `med.*` unaffected.
4. **Voxel/pixel-art aesthetic (`NEAREST`) & zero ADS sightline interference:** cold-weather mouth breath steam particles use soft voxel sprites in `MuzzleBlastPool`, render in both 1P and 3P (`24 m`), and drop cleanly below the 1P sightline during ADS.

---

## Task Breakdown (TDD-First, Atomic Commits)

### Task 1: Protocol `0x3A PlayerVocalEventMsg` + Server Vocal Broadcast
- **Files:**
  - `crates/sector0_protocol/src/{messages,codec}.rs` + `crates/sector0_protocol/tests/wire_roundtrip.rs`
  - `client/src/main/java/com/sector0/client/protocol/Sector0{Messages,Codec}.java` + `Sector0CodecTest.java`
  - `crates/sector0_server/src/{medical_plugin.rs,weapon_plugin.rs}`
- **Wire format `0x3A PlayerVocalEventMsg` (S→C, 30 bytes payload):**
  - `entity_id: u32`, `vocal_kind: u8` (`0=PainSharpHit, 1=PainFracture, 2=PainBleedWeak, 3=PainBurn, 4=PainStomachNausea, 5=ExertionBreath, 6=JumpEffort`), `intensity_q: u8` (`0..255`), `pos: [f64; 3]` (24 B).
- **Server triggers (18 m broadcast radius, per-player rate-limited to prevent spam):**
  - Sharp hit/fracture (`PainSharpHit`) on penetrating ballistic/shrapnel/fracture wound;
  - Fracture load (`PainFracture`) on limping stride / landing with broken leg;
  - Bleed weakness (`PainBleedWeak`) periodically while bleeding/low blood volume;
  - Burn hiss (`PainBurn`) on `DamageCause::Fire` tick;
  - Stomach/nausea (`PainStomachNausea`) on stomach wound / cough / retch;
  - Exertion breath (`ExertionBreath`) when `leg_stamina < 38%` or `leg_exhausted` (rate-limited `1.6..2.8 s`);
  - Jump effort (`JumpEffort`) on 2nd/3rd fatigued jump (`jump_fatigue_stack >= 0.6`).

### Task 2: Varied Multi-Layered Weapon SFX, Flyby Variations & Tinnitus (`sounds.json` + OGG generation + `Sector0AudioEngine` + `SoundEngineMixin`)
- **Procedural/synthesized `.ogg` asset expansion** (using clean PCM->OGG audio tool/script in `client/src/main/resources/assets/sector0/sounds/` — 3–5 distinct `.ogg` variants per event so shots, cracks, reloads, rolls, landings, tinnitus, and all 6 vocal pools sound rich, varied, and authentic without repetition):
  - Weapon shots (`ak12_shot_{near,mid,far,suppressed}_1..4`, `m4a1_shot_{near,mid,far,suppressed}_1..4`, `shot_tail_{indoor,outdoor}_1..3`), mechanical bolt layer (`bolt_clack_1..3`), casings (`casing_{545,556}_bounce_1..3`), movement (`roll_whoosh_1..3`, `land_heavy_1..3`).
  - Bullet flyby: `bullet_crack_near_1..4`, `bullet_crack_mid_1..4`, `bullet_whiz_subsonic_1..3`, `ricochet_{metal,stone}_1..3`.
  - Dedicated mild acoustic tinnitus: `audio/tinnitus_mild.ogg` -> event `audio.tinnitus_mild` (clean high-frequency acoustic ring distinct from explosive `abrams.concussion_ring`).
  - 6 Russian vocal pools under `sounds/med/voice/` and `sounds/player/voice/`: `pain_sharp_hit_1..5`, `pain_fracture_1..4`, `pain_bleed_weak_1..5`, `pain_burn_1..4`, `pain_stomach_nausea_1..4`, `exertion_breath_1..5`, `jump_effort_1..4`.
- **Audio Engine & Mixin Upgrades:**
  - `Sector0AudioEngine.emitWeaponShotAudio`: layer subtle mechanical `bolt_clack` + primary near/mid/far transient + low-end punch + indoor/outdoor tail with `±3%` pitch randomization; trigger mild acoustic tinnitus on ally/self unsuppressed shot within `< 1.8 m` or indoor burst (`enclosure > 0.70`).
  - `SupersonicCrackSolver` & `Sector0AudioEngine.playSmallArmsFlyby`: expand ultra-close tinnitus trigger to `dist < 1.35 m` (when not enclosed in vehicle armor) -> triggers `ConcussionController.addAcousticMild(strength, false)` (`1.8–3.2 s` mild ring via `audio.tinnitus_mild`) + OpenAL EFX low-pass (`AL_LOWPASS_GAINHF -> 0.28` with smooth recovery).
  - `SoundEngineMixin`: combine `MedicalAudioController.computeDrugLowPassGainHf(...)` with `ConcussionController.acousticLowPassGainHf()` (and later Block 5 helmet/NVG low-pass hook via a single `Sector0AudioEngine.computeWorldLowPassGainHf()` aggregator!).
  - `Sector0AudioEngine.handlePlayerVocalEvent`: 3D spatial playback at head position with `evaluateWallOcclusion` attenuation (18 m falloff) for peers + local non-positional/subtle stereo playback for self.

### Task 3: Cold-Weather Mouth Breath Steam (`ColdBreathController`) & Roll/Landing Micro-Dust VFX
- **Files:**
  - `client/src/main/java/com/sector0/client/vfx/ColdBreathController.java` (new, pure testable logic + MC 26.4 biome/warmth probe)
  - `client/src/main/java/com/sector0/client/vfx/Sector0ParticleEmitter.java`
  - `client/src/main/java/com/sector0/client/vfx/MuzzleBlastPool.java`
  - `client/src/test/java/com/sector0/client/vfx/ColdBreathControllerTest.java` (new)
- **Behavior:**
  - Cold predicate: `baseTemp < 0.25` OR snowing OR (night AND `baseTemp < 0.38` AND `y >= 95`), AND no warm heat source block (fire/campfire/lava/lit furnace/magma) within 5 blocks indoors.
  - Living breath cadence: `0.28 Hz` at rest -> up to `0.85 Hz` during exertion (`leg_stamina < 40%`), pain, or vocal groan (syncs directly with `PlayerStaminaSync` & `MedicalDetailedState`).
  - Spawns 2–4 translucent voxel steam puffs at mouth (`head + 0.15 m` fwd-down) drifting upward with player momentum over `1.1–1.8 s` for peers/NPCs within `24 m` AND local 1P (auto-lowered cleanly below sightline while `adsProgress01 > 0.15`).
  - Micro-dust/snow puffs via `findGroundSample` + `classifyTerrain` on combat roll, prone dive, and heavy fatigued landing (`>= 2nd` jump or `fallSpeed >= 3.2 m/s`).

### Task 4: Full Verification (Rust + Java + Live GPU QA)
- Validate `0x3A` golden hex vectors, `sounds.json` schema & every referenced `.ogg` file exists and is valid Vorbis, `ColdBreathController` unit tests, EFX low-pass curve tests, and live `sector0-qa` GPU verification (cold breath puff in snowy biome / high altitude, zero ADS sightline block, roll/landing dust, 0 missing-sound warnings in `client.log`).
