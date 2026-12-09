# Sector-0 User Taste Profile & Animation/Server Review Rubric

Distilled directly from every user playtest, approval, correction, and the 7 reference weapon models uploaded for Sector-0.

---

## 1. User Taste Profile (Approved vs Instant-Fail)

### Explicitly Approved (Preserve & Emulate!)
- **Unified real body (`1P = 3P`):** Seeing your own real articulated torso, worn vest/plates, legs, and arms — zero detached 2D vanilla arms.
- **Smooth continuous locomotion:** Fluid walk/run cycles (`"ты же смог сделать плавные анимации для бега там и т.п, ну так сделай по такой же технологии и..."`).
- **ADS sight picture & optics:** Magnified ocular 3D scope view + darkened eye-relief shadow on movement + calm ADS shooting recoil.
- **1-block mantle (`MANTLE_1B`)** and **A/D-driven prone lateral roll direction**.
- **Low-ready rifle sprint** (always downward low-ready, never flipping erratically muzzle-up).
- **Real live-fire rifle audio** (`CC0` recorded AK & M4 shots) + indoor/outdoor echo + distance falloff.
- **Weapon Visual Aesthetic (7 Reference Guns: M250, Stinger, XM7/MCX Spear, FDE Marksman, Olive Camo Sniper, Desert AR, FN SCAR-H):**
  - Chunky, bold, readable **Minecraft voxel models** (`~60–120` cubes per rifle), NEVER overly dense 500-cube CAD micro-clutter.
  - **Perforated / open-slot handguards** showing the dark barrel underneath, open skeleton stocks, open muzzle brake ports.
  - **Crisp Minecraft pixel-art textures** (`~2–4 px/u`, nearest-neighbor, hand-shaded pixel bevels & camo blocks, NOT blurry realistic photo maps).
  - **High-contrast focal accents:** Bright brass bolt carrier / cartridges inside ejection port, pale cyan/sky optic lens glints, two-tone FDE/Tan + Matte Black or Olive Camo + Dark Gunmetal.

### Repeatedly Rejected (Instant-Fail Defects!)
1. **ANY teleport or 1-frame snap** — grenade pin/cook/throw hands, end of reload left hand, weapon draw/put-away, parkour start/end, gear/plate/helmet equip, ragdoll get-up, or opening inventory mid-animation.
2. **Broken 1P perspective or inside-body/wall clipping** — climbing a 2-block wall, looking down seeing inside the neck stump (must frame from nipple line down), prone chest slab in front of face, combat roll showing inverted torso, camera jerking during draw/holster.
3. **Fake-looking parkour** — vaulting that looks like an upright hop instead of a lateral human speed vault; hands raised in air or gripping air instead of planted on the block top; low-FPS stepped parkour/gear feel.
4. **Weapon-in-body clipping or floating hands** — buttstock piercing through shoulder/back/head, left hand floating in mid-air off handguard, left hand buried inside receiver, right wrist sliding in/out of grip on head turn, bullets firing from thin air or before sprint-to-fire finishes.
5. **Robotic / partial-body motion** — jump freezing stiff, crawling moving only legs instead of full body (pelvis + spine + shoulders + head + BOTH arms + flat grass-skimming legs), boots kicking up into the sky or sinking underground while prone, outward elbow bend / outward arm swing.
6. **Unfinished item interactions** — food/drink not opening cap with offhand or missing mouth, syringes not tapping/jabbing forearm, grenades not pulling pin smoothly or failing to swing arm in 3P.
7. **Synthetic / firecracker gunshot audio** — only real recorded firearms.

---

## 2. Full Animation & Server Review Rubric (Use When Auditing Sector-0)

Score EVERY subsystem against these concrete pass/fail gates and classify findings as **P0 (Broken/Teleport/Clip)**, **P1 (Unnatural/Desynced/Style Mismatch)**, or **P2 (Polish)**:

| # | Subsystem | Concrete Audit Checks |
|---|---|---|
| **A** | **Pose Transitions & Cadence** | Are ALL `Pose11` / `HeldItemPoseLibrary` / `GearClientState` transitions temporally crossfaded? Any `dt`-less `* 0.22f` smoothing? Any 5 Hz / 20 Hz un-interpolated remote progress (`rollProgressQ`, `actionProgressQ`, goggles)? |
| **B** | **1st-Person Perspective & Camera** | Does `totalRearM` / `rollDropYM` / `gearGlancePitch` / `parkourPitch` ever jump in 1 frame? Does climbing/vaulting clip camera into solid walls (`standoff >= 0.36 m`) or chest/vest (`rearM >= 0.16 m`)? Does look-down stay strictly at upper-chest nipple line? Any abrupt torso/gear pop-in/out? |
| **C** | **Parkour (`VAULT_1B`, `MANTLE_1B`, `CLIMB_2B`)** | Does `VAULT_1B` tilt pelvis laterally (`pelRZ ~ -48°`) & scissor legs sideways with a continuous non-stalling arc (NO double `smoothstep` dead stop)? Do hands stay `< 0.85 m` from shoulder & welded ON block/fence surface? Does `CLIMB_2B` clear the wall face? Do WASD/gravity stop fighting `setPos`? |
| **D** | **Grenades (1P & 3P + Server Sync)** | Does Unified 1P play ALL 6 phases (`PIN_PULLING -> PIN_HELD -> COOKING -> WINDUP -> FOLLOW_THROUGH`, plus `PIN_REINSERTING`) smoothly with detached `pin_ring` and zero 1-frame snaps? Is underhand Shift reflected live before release? Are client/server/JSON durations identical? Is peer sync actually sent (no dead `sender == null`)? |
| **E** | **Weapon Models & Aesthetics** | Match the 7 reference guns: `60–120` cubes, hollow optics (`0/9` hits), perforated/slotted handguard showing barrel, bright brass bolt accent, crisp pixel-art texel density (`128x128`/`64x64`, `box_uv: false`, 0 alpha holes), compact buttpad (`<= 9.2 u`), bold size in hands (`1P 1.24 / 3P 1.32`)? |
| **F** | **Weapon Animations & Arm Lock** | Are splines non-uniform/centripetal (zero ringing across uneven keys)? Do clip lengths match server/client durations (`~1.0x`)? Zero single-mag overlap? Zero end-of-reload hand teleport (1P & 3P)? Zero torso/head clipping across ALL 12 stances? Bullets strictly blocked until sprint raise completes? |
| **G** | **Prone Crawl, Roll, Locomotion & Jump/Land** | Full-body prone crawl (pelvis + opposite torso twist + head + arms + flat frog-crawl legs `>= 0.005 m` above grass)? Rifle clear of head/torso? Smooth landing shock absorption & air pose? Inward natural arm swing? |
| **H** | **Gear, Medical, Provisions, Melee & Ragdolls** | Unified 1P=3P clips time-scaled & crossfaded across phases? Smooth gear equip/plate-insert/backpack-pull without 1-frame pops? Live player ragdoll `GETTING_UP` smoothly stands up instead of 1-frame teleport? |
| **I** | **Server Authoritative Sync & Protocol (`crates/`)** | Do server durations (`weapon_plugin.rs`, `parkour.rs`, `gear_plugin.rs`, `medical_plugin.rs`, `grenade_plugin.rs`) match client 1:1? Are all body actions (`0x39`) broadcast cleanly without clobbering flags (e.g. underhand bit) or leaking stale state? |
