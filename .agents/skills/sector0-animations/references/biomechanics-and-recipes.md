# Sector-0 Biomechanics & Animation Recipes

Coordinate frame (upright entity-local meters, `16 u = 1 m`): `+Y` up, `-Z` forward, `+X` right, feet at `Y = 0`, `PELVIS_Y_M = 0.75 m`, `TORSO_H_M = 0.75 m`, `SEG_H_M = 0.375 m`.
`applyBone` order: `rotateY(-rotYDeg) * rotateX(-rotXDeg) * rotateZ(+rotZDeg)`.
- Torso/pelvis (`+Y`): `+rotX` leans forward (`-Z`); `+rotY` turns right (left shoulder forward); `-rotZ` leans right (`+X`).
- Upper limbs (`-Y`): `-rotX` swings forward/up (`-Z`); right `-rotY` / left `+rotY` swings inward across chest; right `+rotZ` / left `-rotZ` abducts outward.
- Lower limbs: elbows `flex ∈ [0..135°]` bend forward (`+rotX`); knees `flex ∈ [0..135°]` bend backward (`-rotX`).
- **In prone (`pelvis.rotX ≈ +87°`)**: pelvis `+Y` points entity-forward (`-Z`) and pelvis `+Z` points entity-up (`+Y`). Therefore `torRZ` = **horizontal snake yaw** (`-torRZ` blades right shoulder back & left shoulder forward!) and `torRY` = **longitudinal shoulder roll**!

---

## 0. Full-Fledged Seamless Articulated Skeleton (Zero Joint Separation, Vanilla Model Preserved)

`ArticulatedPlayerRenderer` already emits every skin, 2nd-layer overlay, and `64×32` armor vertex directly into `VertexConsumer` (no rigid vanilla `ModelPart` cuboids!). Keep the **exact pixel-for-pixel vanilla Minecraft player silhouette and UVs at rest**, while eliminating ALL 5 joint-separation root causes in motion (Mo' Bends / Epic Fight continuous skinning standard):

1. **Continuous Skinned Elbows & Knees (`emitConnectedLimb` replacing rigid 2-box `emitSeg` + `JOINT_OVERLAP_M = 0.036 m`):**
   - A `4 px` thick limb bent `90°` opens an outer V-wedge of `2 px * tan(45°) = 2.0 px (0.125 m)` — `0.036 m` (`0.57 px`) leaves a gaping crack on every sprint/crouch/ADS/crawl pose!
   - Instead, emit each 2-segment limb (`rArmUM+rArmLM`, `lArmUM+lArmLM`, `rLegUM+rLegLM`, `lLegUM+lLegLM`) as ONE continuous 3-ring skinned tube (same `4×12×4` / `3×12×4` rest dimensions and continuous vanilla `64×64` / `64×32` UVs):
     - **Ring 0 (top shoulder/hip):** transformed by `upperM`.
     - **Ring 1 (elbow/knee joint ring at `y = -SEG_H_M`):** shared vertices on the **half-angle bisector matrix** between `upperM` and `lowerM` (with gentle `1 / cos(bend/2)` outer-side width preservation clamped at `≤ 1.18×` so the limb never thins like a pinched straw!).
     - **Ring 2 (wrist/ankle bottom):** transformed by `lowerM` at `y = -SEG_H_M`.
   - Apply the exact same `emitConnectedLimb` helper to base skin, 2nd-layer sleeves/pants, and chestplate/leggings armor so sleeves & armor bend continuously with zero cracks and zero z-fighting!
2. **Continuous Skinned Waist / Spine (`pelvisM` ↔ `torsoM`):**
   - Currently the torso (`y = 0..12 px`) is a single flat-bottom box on `torsoM` while legs pivot on `pelvisM` at `y = 0` — any torso forward lean (`+25°`), twist (`±18°`), or stride opens a wide triangular gap at the waist/lower back!
   - Emit the `8×12×4` torso (and jacket/chestplate/leggings belt) as a **continuous 3-ring skinned mesh** (pixel-identical vanilla `8×12×4` box at rest!):
     - **Ring 0 (`y = 0 px`, hip base):** 100% bound to `pelvisM` (permanently welded to the hip sockets!).
     - **Ring 1 (`y = 4.5 px`, waist):** 50/50 spherical-linear (`slerp`) blend between `pelvisM` and `torsoM`.
     - **Ring 2 (`y = 12 px`, upper chest/shoulders):** 100% bound to `torsoM`.
   - Result: crouching, crawling, vaulting, twisting in combat stance, and rolling bend the waist organically with **zero gap between chest and hips/legs**!
3. **Sealed Hip Sockets (`pelvisM` ↔ `rLegUM` / `lLegUM`):**
   - Extend the upper-thigh top socket `+1.6 px` (`+0.10 m`) upward into the lower pelvis (medially/dorsally tucked with `0.002 m` anti-z-fight inset so it is 100% invisible at rest, AND completely seals the hip wedge even at `89°` prone frog-crawl, `90°` deep crouch, or `1B` vault scissors!).
   - Keep `pelvis` hip sockets seated slightly inward on deep hip flexion (`posY: +0.015 m` socket seat) so thighs never drop below the pelvis floor.
4. **Sealed Anatomical Shoulder Sockets + Clavicle/Scapula Follow (`torsoM` ↔ `rArmUM` / `lArmUM`):**
   - Currently `rArmUM` / `lArmUM` sit flush at `x = ±(4 + armW/2) px` with zero medial overlap, so abducting (`rotZ`) or raising (`rotX`) immediately opens daylight through the armpit/shoulder!
   - Fix BOTH kinematics and geometry (invisible at rest, seamless in motion):
     - **Anatomical clavicle follow in `ArticulatedPlayerPose`:** When an arm raises forward/overhead (`-rotX > 25°`), reaches across chest, or abducts (`|rotZ| > 10°`), shift the shoulder origin smoothly inward (`-0.3..0.8 px`), forward (`+0.2..0.6 px`), and slightly up (`+0.2..0.5 px` overhead) — real human shoulder-girdle motion!
     - **Sealed medial shoulder socket:** Extend the upper-arm medial face (`±1.3 px` tucked inside `torsoM` ribcage, inset `0.002 m` on front/back/top to prevent z-fighting — OR weld the top-medial shoulder vertices onto `torsoM`'s lateral chest wall) so **ZERO daylight can ever appear between arms and chest** at any angle `0°..165°`!
     - **1P upper-chest shoulder support:** Do NOT chop the entire 1P torso flat at `y = 9 px` while shoulders sit at `y = 10 px` (`ArticulatedPlayerRenderer.java:1510`)! Keep the lateral shoulder-wall support (and rear torso) up to `11.5 px` behind the camera near-plane so arms never look disconnected from the chest when glancing down/sideways in 1P.
5. **Sealed Neck Socket (`torsoM` ↔ `headM`):**
   - Extend the head bottom collar `-0.8 px` (`-0.05 m`, inset `0.002 m`) inside the top of `torsoM` so `±65°` head pitch/roll never exposes a floating gap under the chin or occiput.

---

## 1. Per-Entity Temporal Pose Crossfader (Eliminates ALL State-Flip Teleports)

Place ONE shared `dt`-independent pose damper on the final `Pose11` inside `ArticulatedPlayerRenderer` (keyed by `entityId`, separately for 1P local and 3P world):
- Maintain `smoothedPose11` per entity + `lastNs`.
- On any discrete action/stance change (e.g., `prevActionKind != curActionKind` or `prevOverlayTag != curOverlayTag`), set a short transition rate `blendHz` (`14–22 Hz`, i.e. ~`0.10–0.16 s` settle) using `alpha = 1.0f - exp(-dtS * blendHz)` and shortest-angle interpolation `lerpAngleDeg(cur, target, alpha)` on every bone!
- **Exception:** Never lag active high-speed rhythmic gait (`walk`/`sprint`) or `proneBarrelRoll` `360°` spin — only damp across **state changes** (fade a `transitionWeight` from `1 -> 0` over `0.14 s` whenever state tag changes, OR apply fast `22–28 Hz` smoothing to upper-body/action bones while keeping continuous locomotion responsive).
- Apply the exact same `dt`-independent exponential damper (`14–18 Hz`) to `totalRearM`, `rollDropYM`, `parkourPitch`, `parkourRoll`, and `gearGlancePitch` in 1P!

---

## 2. 1-Block Speed Vault (`BODY_ACTION_VAULT_1B`, `0.50 s`, ParCool / Real Parkour Standard)

**Real-world biomechanics:** A speed vault is a **horizontal pendulum swing around ONE planted palm** — NEVER an upright vertical squat-hop!

### World Trajectory (`ParkourController`)
- **Single continuous velocity-preserving Hermite/cubic arc** (NO double `smoothstep` stall at apex!):
  - Horizontal `(x, z)`: smooth ease-out carry from entry sprint speed through apex to far-side landing (`uH = p` blended gently with `smoothstep(p)` so horizontal speed NEVER drops to zero at `p = 0.48`!).
  - Vertical `y`: parabolic vault arc peaking at `apexY = visualTopY + 0.24 m` at `p = 0.44` (`y = startY*(1-p) + targetY*p + vaultLift * sin(p * PI)^0.85`), then landing smoothly on far side!
  - **Preserve exit momentum:** On finish, set horizontal velocity to `0.65 * sprintSpeed` along `(dirX, dirZ)` instead of `setDeltaMovement(0, 0, 0)`!
  - **Fence/wall shape awareness:** Sample `VoxelShape` outline top (`visualTopY`) and rail center (`0.50` for centered thin fences/walls) so the planted palm lands squarely ON the fence rail, never floating in front of it.

### 11-Bone Choreography (Left palm plants on block, body & legs slice horizontally to the RIGHT)
| Phase | `p` | Pelvis | Torso (child) | Head | Left Arm (Planted IK + FK) | Right Arm (Balance) | Legs (Lateral Scissor!) |
|---|---|---|---|---|---|---|---|
| **1. Plant & Launch** | `0.00–0.20` | `posY: -0.08 -> +0.06`, `rotX: +18°`, `rotZ: -16°` | `rotX: +14°`, `rotY: +12°`, `rotZ: -8°` | Eyes ahead (`rotZ: +16°` horizon lock) | Reaches forward-down (`rotX: -52°`), **world IK locks palm on block top (`blend 0->1`)** | Swings up-outward (`rotX: -28°, rotZ: +28°`, elbow `34°`) | Lead R knee drives up (`-64°, knee 92°`); trail L pushes off (`+22°, knee 28°`) |
| **2. Horizontal Pendulum Apex** | `0.20–0.62` | **`posY: -0.22 m` (hugs block so left shoulder stays `< 0.78 m` from planted hand!!)**, `posX: +0.18 m`, **`rotX: +26°`, `rotY: -22°`, `rotZ: -48°`** | `rotX: +12°`, `rotY: +20°` (chest faces downrange), `rotZ: -12°` | Counter-rolls **`+36°`**, stays looking past obstacle | **Firmly planted on block top (`IK = 1.0`, distance `< 0.78 m` -> ZERO detachment!)**, straightens pushing off (`elbow 22° -> 10°`) | Sweeps back-outward (`rotX: +20°, rotZ: +36°`, elbow `44°`) | **Scissor horizontally over right side**: R leg extends (`rotX: -48°, rotZ: +26°, knee 58°`); trail L tucks behind (`rotX: -22°, rotZ: +18°, knee 94°`) |
| **3. Push-Off & Stride Landing** | `0.62–1.00` | Unrolls `rotZ: -48° -> 0°`, `posY: -0.14*landDip -> 0`, `posX -> 0` | Absorbs landing (`rotX: +12°*landDip -> 0`) | Levels smoothly | Pushes off (`IK fades 1->0` over `0.56–0.74`), returns to sprint swing | Counter-swings forward into sprint stride | R foot plants & absorbs (`knee 62°*landDip`), L leg trails cleanly into next sprint step |

- **1P Perspective during Vault:** Do NOT erase `pelvis` motion, and do NOT snap `totalRearM`! Smoothly bank 1P camera roll (`-14° * apex`) + slight downward pitch (`+7° * apex`) + smooth eye-Y dip matching the horizontal vault body, while keeping torso/vest cleanly behind camera near-plane (`rearM` smoothly eased, NEVER snapped to `0.08 m`!).

---

## 3. 2-Block Wall Climb / Mantle (`BODY_ACTION_CLIMB_2B`, `0.92 s`)

**Anti-Clip Wall Rule:** Player AABB half-width is `0.30 m` and 1P camera near-plane is `0.05 m`.
- **Wall standoff during hang & pull-up (`p ∈ [0.00, 0.58]`):** Keep player center at **`>= 0.38 m` outside the wall face** (NEVER `0.12 m` inside the wall!). Only glide horizontally over the ledge top AFTER feet/hips rise above `ledgeTopY - 0.35 m` (`p ∈ [0.58, 1.00]`).
- **Disable conflicting vanilla gravity/WASD** during active parkour (`KeyboardInputMixin` zeros movement inputs while `parkourController.isActive()`), AND interpolate entity render position from the **exact same render-FPS clock** as the skeleton/IK so hands & camera never drift 55 ms apart!

### 3-Phase Heavy Pull-Up Choreography
1. **Ledge Grab & Compression (`0.00–0.24`):** Both hands plant onto ledge top (`Y = ledgeTopY + 0.035`), knees tuck sharply toward wall (`rLegUX = -42°, knee = 82°`), head looks up at ledge (`-18°`), `pelY = -0.12 m` hanging load.
2. **Pull-Up Heave & Elbow Pivot (`0.24–0.64`):** Arms stay **100% world-locked on the ledge** while pelvis rises smoothly (`pelY` climbs as shoulders pass ledge height -> elbows flare outward `rotZ = ±22°` and transition from pulling UP to pressing DOWN onto palms!), legs kick/drive against the wall face, torso leans forward over ledge (`torRX = +24°`), occasional muffled exertion grunt at `p = 0.28`.
3. **Mantle Press-Up & Knee Hook (`0.64–1.00`):** Palms press off top surface (`IK fades 1->0` over `0.72–0.88` while hands are still within `0.75 m`!), lead right knee hooks up onto block top (`rLegUX = -78°, rKnee = 108°`) while chest rises upright into standing stance with heavy shoulder settle.
- **1P Perspective during Climb:** Keep `totalRearM` smoothly at `>= 0.16 m` (never `0.08 m` into chest/vest!), and tilt 1P camera smoothly: look up at ledge (`-10°` on grab) -> nod down toward hands as chest passes rim (`+12°` on elbow pivot) -> level out smoothly (`0°` on stand-up), with subtle lateral exertion sway (`±4°` roll) — ZERO perspective breaks or wall-inside-camera frames!

---

## 4. Frag Grenade 6-Phase Choreography (Unified 1P = 3P, Zero Teleports)

**Single Source of Truth Timings (Client == Server == JSON):**
- `PIN_PULLING`: **`0.40 s`**
- `PIN_HELD` / `COOKING`: hold until throw or fuze (`4.2 s` M67 / `3.8 s` F1)
- `THROW_WINDUP`: **`0.18 s`**
- `THROW_FOLLOW_THROUGH`: **`0.32 s`**
- `PIN_REINSERTING`: **`0.24 s`**

**Anti-Bug Invariants:**
1. **Single Unified Pipeline:** Local 1P, local F5, and remote 3P ALL drive the same 11-bone `HeldItemPoseLibrary` phases (with `GRENADE_CONTROLLER` wired into local PoseInput AND keeping the grenade mesh visible in hand even when the last grenade in the stack is consumed on `StartCook`!). Render the detached `pin_ring` welded to the left palm during `PIN_PULLING`/`PIN_HELD`/`COOKING`/`PIN_REINSERTING`!
2. **Smooth Continuous Phase Transitions:**
   - Every transition (`IDLE -> PIN_PULLING -> PIN_HELD -> COOKING -> THROW_WINDUP -> THROW_FOLLOW_THROUGH -> IDLE`, plus `PIN_REINSERTING`) blends via the per-entity `Pose11` crossfader (`0.12–0.16 s`) — ZERO 88°/176° single-frame snaps!
   - **Underhand preview:** Read `shiftDown` continuously while in `PIN_HELD`/`COOKING` (NOT only at RMB release!) so holding Shift smoothly lowers the throwing arm into bowling windup BEFORE release!
   - **In 1P visibility framing:** During `COOKING` / `THROW_WINDUP`, keep the throwing hand framed at `rArmUX = -108°` (visible on upper-right edge of 1P screen AND clearly cocked overhead in 3P!) instead of `-148°` buried behind the skull.
3. **Server-Echo Race Guard:** While local `GRENADE_CONTROLLER` is in `THROW_FOLLOW_THROUGH` or `PIN_REINSERTING`, NEVER fall through to stale server `ENTITY_GRENADE_STATES`!
4. **Fix Dead Peer Sync & Remote Durations:** Send `MOVEMENT_EVENT_GRENADE_*` unconditionally when `sender != null`, encode underhand flag in `0x39` / `BODY_ACTION_ITEM_THROW`, and add exact durations (`0.40, 4.20, 0.32`) to `smoothRemoteActionProgress01`.

---

## 5. Full-Body Prone Crawl & Barrel Roll

- **Prone Crawl (armed & unarmed):** Drive ALL 11 bones in phase (`crawlPhase = walkPos * 0.6662 * 1.25 + timeSec * 4.8`):
  - Pelvis: lateral shift `pX = cSin * 0.028..0.036 m`, vertical grass clearance `pY = -0.562 + |cSin| * 0.020 m` (belly flush on grass, boots strictly `>= 0.005 m` above grass!), pitch rock `pRX = 87.2 + cCos * 1.6°`, hip snake yaw `pRZ = cSin * 8.2..9.8°`.
  - Torso: **OPPOSITE** counter-snake yaw `torRZ = -13° - cSin * 9.5°` (armed) / `-cSin * 12°` (unarmed) + shoulder roll `torRY = cSin * 12..14°`.
  - Head: counter-stabilizes yaw & roll to keep sightline steady.
  - Arms: active alternating elbow pull (`±20..32°` FK unarmed; dynamic rifle rock + alternating elbow poles armed with diagonal `-20°` forward-left rifle cradle strictly clear of head & torso!).
  - Legs: commando frog-crawl (`rotY = ±89°`, alternating thigh pull `-4..-40°` and knee push `8..72°`) gliding flat ON the grass — NEVER kicking heels into the sky!
- **Prone Barrel Roll:** Spin `360°` around longitudinal spine (`proneBarrelRoll = true` -> `pelvis.rotateY(rotZDeg)` after `rotateX(-87°)`), driven by A/D input, rifle rigidly parented to `torsoM`, and **remote `0x39` `rollProgressQ` smoothly extrapolated at 144 Hz** (never 5 Hz stepped!).

---

## 6. TaCZ / Superb Warfare Weapon Animation Standards

1. **Non-Uniform / Centripetal Catmull-Rom Splines:** Replace uniform `catmullRom` in `MedicalAssetRegistry.java` with centripetal (`alpha = 0.5`) or time-normalized Hermite interpolation, and wrap tangents cyclically on `loop = true` clips. Keep adjacent keyframe spacing ratios `<= 4:1` on `catmullrom` tracks.
2. **Real-Time Authored Clips (Zero 2x Time-Stretching):** Author `ak12_2023` & `m4a1_block2` clips directly at live durations (`draw = 0.70 s`, `draw_first = 1.30 s`, `put_away = 0.38 s`, `reload_tactical = 3.65–3.75 s`, `reload_empty = 4.10–4.25 s`) with tactile beats:
   - **Anticipation** (subtle `0.12 s` cant/dip before mag release) -> **Crisp Mechanical Action** (`cubic_in_out` mag release, straight/rock-and-lock extraction, firm upward seat with **upward rifle recoil + camera counter-kick**) -> **Follow-Through & Settle** (`0.25 s` organic overshoot returning to exact `[0,0,0]`).
3. **Zero End-of-Reload Hand Teleport (1P & 3P):**
   - 1P: Return left fist smoothly to `hand_left_ik` over `p = 0.74..0.94` (tac) / `0.80..0.96` (dry), NEVER fall back to legacy procedural reload on clips with authored animations, and keep `smoothed1PLeftFistM` active post-reload until `< 4 mm` from target.
   - 3P: Ramp `supportIkBlend` `0 -> 1` via `smoothstep` over `p = 0.76..0.98` from `skel.leftHandTipPos()` to `leftWristTarget` (clamped along rail line via `clampSupportWristToReach`).
4. **3P Bladed Rifleman Stances & Zero Clipping:** Blade torso `+22°` (hipfire) / `+28°` (ADS) / `torRZ = -14..-18°` (prone) so right shoulder forms a flush front buttstock pocket, left shoulder advances toward handguard, and rifle spine clears BOTH torso (`±0.225, 0..0.725, ±0.105`) and head (`±0.225, 0..0.475, ±0.225`).

---

## 7. Gear, Medical, Consumables & Ragdoll Get-Up

- **Gear (`GearClientState`):** Every `computeThirdPersonGearArms` action MUST ramp cleanly from/to idle (via shared `Pose11` crossfader), smoothly interpolate strap visibility/angles, and smoothly damp `computeFirstPersonGearGlancePitchDeg` on cancel.
- **Medical & Provisions (`MedicalPoseAnimator` / `HeldItemPoseLibrary`):** Unify 1P=3P bone clips (time-scale clips cleanly to phase duration), crossfade between multi-phase clips (`OPENING -> CONSUMING -> CLOSING`) so caps/wings/straps never reset mid-action, and keep syringe/canteen/MRE contact dead-center on forearm/mouth without instant `rollDropYM` jumps.
- **Live Ragdoll `GETTING_UP` (`HumanoidRagdollSolver`):** Over the `1.1 s` `getUpAlpha`, actively interpolate pelvis + spine + limbs from ragdoll ground pose -> kneeling push-up (`0.45`) -> crouched rise (`0.80`) -> standing (`1.00`) so the player NEVER lies flat for 1.1 s and teleports upright in 1 frame!
