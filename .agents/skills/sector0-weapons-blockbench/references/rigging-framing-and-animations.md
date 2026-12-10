# Visible-Arms Rigging, 1P/3P Framing & Animation Choreography

Sector-0 renders **live, visible articulated Minecraft arms** directly gripping every firearm in BOTH first person (`FirstPersonArmRenderer`) and third person (`ArticulatedPlayerRenderer`). Models and animations MUST be engineered for visible hands — never for disembodied floating guns.

---

## 1. Mandatory Sector-0 Bone Tree & Anchor Parity

```text
root                                pivot [0, 0, 0]
 ├─ camera                          pivot [0, 2.2, 10.0]  <- 1P camera kick/weight rotation bone
 ├─ right_arm_root                  pivot [-3.5, -2.0, 6.0]
 │   └─ right_forearm               pivot [-3.5, -2.0, 2.0]
 ├─ left_arm_root                   pivot [3.5, -2.0, 2.0]
 │   └─ left_forearm                pivot [3.5, -2.0, -4.0]
 └─ weapon_root                     pivot [0, 0, 0]
     └─ weapon_body                 pivot [0, 1.5, 0]     <- recoil, cant, sway, draw, sprint
         ├─ receiver                (main chassis/frame, 0.06 u trigger guard cutout)
         ├─ top_cover               (dust cover / upper receiver top rail)
         ├─ handguard               (hollow M-LOK / forend cutout shell)
         ├─ barrel_assembly         (45° rotated barrel, gas block — glows on heat/FLIR!)
         ├─ stock                   (fixed / folding / thumbhole / cheek rest)
         ├─ pistol_grip             (angled +15°..+21° X rearward!)
         ├─ irons_front             (folds -90° X on M4 when optic mounted)
         ├─ irons_rear              (folds -90° X on M4 when optic mounted)
         ├─ bolt_carrier            (reciprocating slide/bolt — +Z rearward stroke!)
         ├─ charging_handle         (child of weapon_body on AK/M4/SVDS; child of bolt_carrier on AWM so -60° Z lifts handle while bolt_carrier slides +Z!)
         ├─ trigger                 (angled -14°..-20° X forward; pulls +22° X on shot!)
         ├─ fire_selector           (pivots by Semi/Auto mode)
         ├─ mag_release             (paddle / push-button)
         ├─ bullet_chamber          (visible brass cartridge in ejection port)
         ├─ bolt_catch              (left-side +X paddle/slide-stop on M4/Glock/Deagle)
         ├─ eject_port_flap         (dust cover flap on M4)
         ├─ muzzle_point            (cubes: []; exact bore tip for muzzle flash & vapor wake)
         ├─ eject_port              (cubes: []; exact port on -X right side for brass ejection)
         ├─ sight_iron_aim          (cubes: []; exact rear-notch eye alignment point for iron ADS!)
         ├─ hand_right_ik           (cubes: []; exact rear-middle of baked rotated pistol grip)
         ├─ hand_left_ik            (cubes: []; underside of handguard on rifles; centered X=0 front-of-grip/under-trigger-guard on pistols!)
         ├─ slot_optic              (cubes: []; top rail mounting pivot, X=0, Y > 2.5)
         ├─ slot_muzzle             (cubes: []; barrel thread tip)
         ├─ slot_underbarrel        (cubes: []; underside forend rail)
         ├─ slot_tactical_side      (cubes: []; side rail — right = -X, left = +X)
         ├─ slot_mag                (cubes: []; primary magazine pivot inside magwell)
         └─ slot_mag_extra          (cubes: []; fresh/swapped mag — NEVER visible alongside slot_mag!)
```

### `.sector0.json` Parity Rule
Every coordinate in `<weapon>.sector0.json` (`muzzle_point`, `eject_port`, `slot_optic`, `slot_muzzle`, `slot_underbarrel`, `slot_tactical_side`, `slot_mag`, `hand_right_ik`, `hand_left_ik`, `ads_iron_eye_offset_u`) MUST match the corresponding `.geo.json` bone pivot **to 0.01 u** with identical raw-geo X sign! Also include `"ads_iron_eye_relief_m"` (`0.24` rifles/DMRs, `0.26` snipers, `0.44` pistols).

---

## 2. Visible-Arms 1P & 3P Framing Formulas (`WeaponWorldRenderer.java`)

### First-Person Framing (70° VFOV, Near Plane `0.05 m`)
1. **Arm Thickness & Scale Balance:**
   - Set 1P `armThicknessScale = Mth.lerp(adsT, 0.46f, 0.42f)` (Classic `4 px` arm = **`11.5 cm` hip / `10.5 cm` ADS**, instead of `16.3 cm` giant bricks!) paired with bold weapon cross-sections (`WEAPON_1P_SCALE = 1.28f` rifles / `1.36f` pistols -> `arm_W / handguard_W ≈ 1.25–1.55×`, `arm_W / grip_H ≈ 0.62–0.75×`).
2. **Camera-Anchored Shoulders (NEVER Floating Under the Chin!):**
   - Compute `rightShoulderCam = (+0.27, -0.32, +0.10) m` and `leftShoulderCam = (-0.27, -0.32, +0.08) m` in **view space**, then transform into weapon-local space by `invWeaponMat`!
   - Both arms now enter cleanly from the lower-left and lower-right corners of the screen at natural anatomical angles regardless of weapon length, sprint, cant, or reload!
3. **Hipfire Placement (Both Hands Visible, Zero Near-Plane Clipping):**
   - **Rifles (`ak12_2023`, `m4a1_block2`):** `hip = (+0.168, -0.148, -0.435) m`, `rot = (pitch +1.0°, yaw +1.8°, roll -1.8°)`. Right fist sits inside viewport (`NDC Y ≈ -0.68`), left hand visibly cradles lower handguard (`NDC Y ≈ -0.52`), rear buttstock stays clear of near plane!
   - **Long Snipers (`awm_338`, `svds`):** `hip = (+0.172, -0.152, -0.475) m`, `rot = (pitch +0.8°, yaw +1.6°, roll -1.6°)`. Long stock stays clean, heavy barrel & scope sit bold and heroic.
   - **Pistols (`glock17`, `deagle_50`):** `hip = (+0.118, -0.116, -0.505) m`, `rot = (pitch +0.8°, yaw +1.4°, roll -1.2°)`. True extended-arm framing showing **slide, grip, AND both distinct gripping hands** (`NDC Y ≈ -0.58..-0.68`)!
4. **Non-Overlapping Grip Contact Offsets:**
   - **Rifle/Sniper Left Fist:** Offset strictly below handguard bottom by `-(armHalfD * 0.68)` with palm-up forearm twist (`+38°`) so the top of the left hand cradles the handguard instead of swallowing the receiver!
   - **Pistol Two-Hand Weaver / Isosceles Support Hand:** Because `hand_left_ik` sits centered (`X = 0`) at the front of the grip / under the trigger guard in `.geo.json`, `WeaponWorldRenderer` applies the single non-colliding lateral cup offset in weapon-meter space (`rightFist` behind backstrap `hand_right_ik + (+0.012, -0.012, +0.022) m`; `leftFist` cupped left/lower/forward `hand_left_ik + (-0.056, -0.024, -0.018) m`, elbow pole `(-0.72, -0.55, +0.18)`) -> center-to-center fist separation `>= 0.90 × armW` (`~10.5 cm`) with zero flesh-on-flesh Z-fighting!
5. **Bone-Driven Iron & Optic ADS:**
   - Resolve `sight_iron_aim` bone (fallback `ads_iron_eye_offset_u`) and place it at `(0, 0, -adsIronEyeReliefM)`: **`0.24 m`** rifles, **`0.26 m`** snipers, **`0.44 m`** pistols! Pistols NEVER jam into the player's nose!
   - Keep `CameraMixin` lower FOV clamp at **`6.0°`** so 8× magnified scopes (`optic_pm2_8x`) achieve full true magnification.

### Third-Person Framing (`ArticulatedPlayerRenderer` + `ArticulatedPlayerPose`)
1. **3P Scale:** `WEAPON_3P_SCALE = 1.44f` (rifles/snipers) / `1.68f` (pistols) so weapons read with heroic MCSP presence in `25 cm` vanilla 3P hands.
2. **Shoulder-Seated Rifle Buttstocks:** Pull `reachFwd` rearward (`~0.33 m` ADS, `~0.36 m` hip) so the stock butt rests cleanly in the right shoulder pocket AND the left support arm distance drops to `~0.68–0.74 m` (natural bent elbow, zero straight-arm clamp!).
3. **3P Support Wrist Underside Offset:** Offset `supportWristTarget` downward by `-0.085 m` along weapon `-Y` so the top face of the 3P hand cradles under the handguard instead of cutting through the barrel.
4. **Distinct 3P Pistol Stance:** Squared Isosceles stance (`torRY ≈ +6°`, `headRZ = 0°`, weapon centered `X ≈ +0.02 m`, extended forward `0.48 m`) with laterally separated support wrist (`-0.095 m` X, `-0.035 m` Y) so the two 25 cm arms visibly frame the pistol instead of fusing into one block!

---

## 3. Lively MCSP/Tarkov Animation Choreography Recipes

All animations MUST close smoothly to rest `[0, 0, 0]` (`analyze_animation` = 0 `unclosed_rest_pose`, 0 `velocity_spike`, 0 `dual_visible_overlap`, 0 `sound_effect_out_of_bounds`). Prefer smooth `catmullrom` curves with evenly spaced keyframes for organic arcs, and crisp `linear` keys for sharp mechanical bolt/slide snaps and stepped scale swaps!

### A. Recoil (`fire`, `fire_ads`, `fire_last_round`) — Punch Back Into Elbow & Shoulder!
| Weapon | Length | `weapon_body` Pos Peak `(dx, dy, dz)` | `weapon_body` Rot Peak `(rx, ry, rz)` | `bolt_carrier` `dz` | `camera` Rot Peak |
|---|---|---|---|---|---|
| `ak12_2023` | `0.38 s` | `(0.0, +0.18, +2.05)` | `(-2.8°, ±0.5°, +1.8°)` | `+2.8 u` (fast 0.04s back, 0.10s forward) | `(-1.2°, +0.3°, +0.9°)` |
| `m4a1_block2` | `0.36 s` | `(0.0, +0.14, +1.75)` | `(-2.2°, ±0.4°, +1.4°)` | `+2.5 u` (`+2.5` hold on `fire_last_round`) | `(-0.9°, +0.2°, +0.7°)` |
| `awm_338` | `0.58 s` | `(0.0, +0.55, +4.10)` | `(-8.5°, +0.9°, +4.2°)` | `0` (manual `bolt_cycle`!) | `(-3.2°, +0.6°, +2.2°)` |
| `svds` | `0.46 s` | `(0.0, +0.38, +3.10)` | `(-5.6°, +0.7°, +3.0°)` | `+3.4 u` (+ `charging_handle`) | `(-2.1°, +0.5°, +1.5°)` |
| `glock17` | `0.30 s` | `(0.0, +0.22, +1.55)` | `(-6.5°, ±0.4°, +1.6°)` | `+2.05 u` (hold on `fire_last_round`) | `(-0.9°, +0.2°, +0.6°)` |
| `deagle_50` | `0.52 s` | `(0.0, +0.62, +3.65)` | `(-14.5°, +1.1°, +4.8°)` | `+2.45 u` (hold on `fire_last_round`) | `(-2.8°, +0.7°, +2.1°)` |

*Timing shape:* Peak at **`t = 0.035–0.055 s`** (snappy violent punch into the shoulder/elbow!), slight damped counter-dip at **`t = 0.16–0.22 s`** (human muscle bracing recovery — MCSP `Control.Brace`), smooth settle to `[0, 0, 0]` by clip end!

### B. Manual Bolt Cycle (`awm_338` `bolt_cycle`, `1.28 s` — Visible Right Hand Tracking!)
- `0.00–0.16 s`: Weapon cants cleanly left `weapon_body rot = [+6°, -6°, +14°]` (exposing right-side silver bolt handle to camera!), right hand releases pistol grip.
- `0.16–0.30 s`: **`charging_handle` lifts UPWARD (`rotZ = -60°`)** while weapon dips slightly (`dy = -0.35`, `cam rotZ = +1.4°`).
- `0.30–0.54 s`: `bolt_carrier` pulls sharply rearward **`dz = +3.65 u`** (`sound_effects: "bolt_back"` at `0.34 s` → ejects spinning `.338` brass casing!).
- `0.54–0.76 s`: `bolt_carrier` drives briskly forward `dz = 0.0` (`sound_effects: "bolt_close"` at `0.68 s`), weapon bumps slightly forward `dz = -0.45 u`.
- `0.76–0.92 s`: **`charging_handle` snaps DOWN locked (`rotZ = 0°`)** with a crisp micro-jolt (`cam rotZ = -0.9°`).
- `0.92–1.28 s`: Right hand returns to pistol grip, weapon settles smoothly back on target `[0, 0, 0]`.

### C. Snappy Tarkov/MCSP Reloads (`reload_tactical` & `reload_empty`)
**Catalog Reload Durations (1:1 Rust == Java == JSON):**
- `ak12_2023`: `2.15 s` tac / `2.70 s` dry (`sound_effects`: `mag_release`, `mag_out`, `mag_in`, `mag_slap`, `bolt_back`, `bolt_forward`)
- `m4a1_block2`: `2.05 s` tac / `2.50 s` dry (`mag_release`, `mag_out`, `mag_in`, `mag_slap`, `bolt_release`)
- `awm_338`: `2.35 s` tac / `2.95 s` dry (`mag_release`, `mag_out`, `mag_in`, `mag_slap`, `bolt_back`, `bolt_close`)
- `svds`: `2.30 s` tac / `2.85 s` dry (`mag_release`, `mag_out`, `mag_in`, `mag_slap`, `bolt_back`, `bolt_forward`)
- `glock17`: `1.65 s` tac / `1.95 s` dry (`mag_release`, `mag_out`, `mag_in`, `mag_slap`, `pistol_slide_release`)
- `deagle_50`: `1.85 s` tac / `2.30 s` dry (`mag_release`, `mag_out`, `mag_in`, `mag_slap`, `pistol_slide_pull`, `pistol_slide_release`)

**Universal Visible-Hands Choreography Rules (all timings in normalized phase fraction `p = t / length`):**
1. **Cant for readability (`24°–36°`):** Roll `weapon_body` so the player clearly sees the magwell, the golden brass cartridges on top of the incoming mag, and the left hand gripping/slapping the mag!
2. **Sharp Tarkov pacing (`p = 0.00..0.58`):** Release latch (`p = 0.08–0.14`) → **brisk downward/rock-out yank (`p = 0.14–0.28`)** → drop off bottom of screen (`y = -13 u`, exact stepped `slot_mag` `scale=0` ↔ `slot_mag_extra` `scale=1` swap!) → **brisk upward sweep into magwell (`p = 0.36–0.50`)** → **decisive bottom palm-slap bounce (`p = 0.50–0.58`, weapon kicks `+0.45 u` up + camera nod!)**!
3. **Dry-reload chambering phase (`p = 0.60..0.94`, i.e. `0.70–1.00 s` on rifles/snipers, `0.45–0.75 s` on pistols):**
   - **M4A1:** Roll CW (`-24°` Z, exposing `+X` left-side `bolt_catch`), left hand sweeps up to `bolt_catch`, firm thumb/palm slap (`bolt_catch` `-X` press, `bolt_carrier` snaps `2.5 -> 0` + weapon right-jolt!).
   - **AK-12 / SVDS:** Roll CCW (`+24°..+30°` Z, exposing `-X` right-side charging handle), right hand lifts to `-X` charging handle, yanks back `3.4 u` and releases cleanly forward!
   - **AWM `.338`:** Left hand returns to forend; roll CCW (`+16°` Z); right hand lifts bolt `-60°` Z (`p = 0.64–0.70`), pulls `+3.65 u` (`p = 0.70–0.78`), drives forward (`p = 0.78–0.85`) and locks `0°` Z (`p = 0.85–0.90`)!
   - **Glock 17:** Roll CW (`-26°` Z, exposing `+X` left-side `bolt_catch`), left thumb flicks slide-stop (`bolt_carrier` slams `2.05 -> 0`!).
   - **Desert Eagle `.50 AE`:** Left hand transitions smoothly from seated mag (`slot_mag`) up OVER top of the heavy stainless slide (`bolt_carrier`), grips & yanks `+2.45 u`, slams forward with authoritative muzzle nod!

### D. Lively Locomotion & Inspection (`idle`, `walk_*`, `run_*`, `draw`, `put_away`, `mag_check`, `inspect`)
- **`idle` (`2.6 s` loop):** Gentle breathing figure-8 (`dy ±0.16 u`, `rx ±0.45°`, `rz ±0.35°`), never dead static!
- **`walk_forward` / `walk_backward` / `walk_strafe_l` / `walk_strafe_r` (`0.76 s` loop):** Crisp 2-step cadence (`dy` double-frequency bounce `±0.28 u`, `dx` single-frequency sway `±0.35 u`, `rz ±1.4°` per footstep; strafe clips add subtle `±3.5°` roll bank into the strafe direction!).
- **`run_start` (`0.22 s`) → `run_loop` (`0.54 s` loop) → `run_end` (`0.24 s`):** Assertive tactical **low-ready** diagonal cant (`weapon_body rot = [+14° (muzzle DOWN), +26° (across chest toward screen-left), +18° (roll CCW)]`, raw-geo `pos = [+1.1 (screen-left), -1.6 (down), +0.4 (back)]`) with brisk rhythmic figure-8 stride swing (`dx ±1.2 u`, `dy ±0.9 u`, `rz ±4.5°`) — visibly energetic while keeping both hands gripping naturally!
- **`draw` (`0.42 s`) / `draw_first` (`1.35 s`) / `put_away` (`0.32 s`):** Sweep briskly up from lower-right holster/sling (`dy = -5.5 u`, `rx = +26°` muzzle tilted downward rising up to `0°`, `rz = +22°`) with slight settle overshoot (`+0.3 u`) into ready pose (`draw_first` adds a full mechanical bolt/slide press-check!).
- **`mag_check` (`1.55 s`) & `inspect` (`2.40 s`):** Cant CCW (`+34°` Z) then CW (`-30°` Z) to showcase both receiver sides, bright brass top rounds, and smooth return to `[0, 0, 0]`.
