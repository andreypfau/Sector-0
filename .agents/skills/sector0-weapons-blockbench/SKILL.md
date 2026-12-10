---
name: sector0-weapons-blockbench
description: Use when creating, rebuilding, texturing, rigging, framing, or animating firearms, magazines, optics, or muzzles in Blockbench MCP (0.4.1) for Sector-0 — especially when weapon models look skinny, flat, or noisy, pistol grips or magazines tilt backward, visible 1P/3P hands clip or swallow the gun, or reload/bolt/recoil animations feel stiff or misaligned.
---

# Sector-0 Weapons & Animations in Blockbench MCP (MCSP Standard)

## Overview

Build Minecraft-native tactical firearms and lively first-/third-person animations whose **proportions, crisp `2.0 px/u` discrete pixel art, flat alpha-cutout silhouettes, and visible-arms choreography** match the MCSP benchmark while fitting Sector-0's unified articulated body renderer (`WeaponWorldRenderer` + `FirstPersonArmRenderer` + `ArticulatedPlayerRenderer`).

**Core principle:** A firearm in Minecraft is judged side-by-side against blocky Minecraft hands (`4×4 px` in 3P, scaled forearms in 1P). Literal skinny CAD widths, random high-frequency RGB noise, and hand-ignoring clip poses make even 200-cube guns look awful. Bold Minecraft-readable cross-sections (`55–95` cubes), uniform `2.0 px/u` curated pixel art (`24–45` colors), flat alpha-cutout details, and visible-arms-first animation framing make every weapon look iconic.

## When to Use

- Building a new firearm (rifle, DMR, bolt-action sniper, pistol), optic, magazine, or muzzle in Blockbench MCP.
- Rebuilding models that look skinny, blocky, noisy, or misproportioned in 1P/3P hands.
- Fixing inverted pistol grips, backward-curving magazines, downward-clipping bolt handles, or floating hands/shoulders.
- Authoring or reworking weapon animations (`idle`, `run_loop`, `fire`, `bolt_cycle`, `reload_tactical`, `reload_empty`, `draw`, `draw_first`, `put_away`, `inspect`, `mag_check`).

Do NOT use for tanks, vehicles, UAVs (use `modeling-military-blockbench`), or player parkour/grenade/medical full-body poses (use `sector0-animations`).

---

## The 10 Non-Negotiable Laws

### 1. Minecraft-Hand Proportions First (Never Skinny Toothpicks)
Every firearm's cross-section MUST satisfy these ratios against the visible arms:
- **1P `arm_W / handguard_W <= 1.75×`** and **`arm_W / grip_H <= 0.85×`** (target `1.3–1.6×` and `0.65–0.80×`).
- **3P `arm_W / gun_H <= 0.75×`** (where `gun_H` = full vertical silhouette from top sight/rail to grip/mag base at `WEAPON_3P_SCALE`) so 25 cm vanilla arms never swallow the rifle or pistol.
- **Cube budget (gun `.geo.json` only, excluding separate magazine/optic/muzzle files; enforced by `WeaponProceduralPhysicsTest` `[35, 90]` rifles / `[20, 90]` pistols):**

| Class | Gun Cubes | Receiver W×H (u) | Grip W×H (u) | Total L (u) | Mag W×H×D (u) |
|---|---|---|---|---|---|
| Assault Rifle (`AK`/`M4`) | 60–86 | `2.1–2.4 × 3.8–4.4` | `1.5–1.6 × 4.2–4.8` | `28–33` | `1.35 × 6.8–8.0 × 3.0–3.4` |
| Bolt-Action Sniper (`AWM`) | 62–88 | `2.1–2.5 × 3.8–4.3` | `1.5–1.6 × 4.4–4.8` | `38–42` | `1.35 × 4.4–5.0 × 3.4` |
| Semi-Auto DMR (`SVDS`) | 60–86 | `2.1–2.4 × 3.8–4.3` | `1.5–1.6 × 4.2–4.6` | `35–38` | `1.35 × 5.6–6.2 × 3.5` |
| Compact 9mm Pistol (`Glock`) | 42–60 | `1.6–1.75 × 2.3–2.5` (slide+frame) | `1.45–1.55 × 4.6–5.0` | `10.2–11.2` | `1.20 × 4.8 × 2.0` |
| Heavy Magnum Pistol (`Deagle`) | 48–68 | `1.85–2.05 × 2.7–3.0` (slide+frame) | `1.55–1.65 × 4.8–5.2` | `12.6–13.8` | `1.30 × 5.0 × 2.4` |

### 2. Exact Axis & Rotation Sign Contract (Zero Inverted Parts)
Sector-0 renders raw `.geo.json` through `mirrorScale = scaling(-invU, invU, invU)` and loads static vs animated rotations with **opposite signs**:

| Context | Engine Code | Rule to Obey |
|---|---|---|
| Model forward / up / right | `WeaponWorldRenderer` (`mirrorScale -X`) | Muzzle = **`-Z`**, Stock = **`+Z`**, Up = **`+Y`**, **Weapon's own RIGHT side (ejection port, AK/SVDS/AWM bolt handle) = `-X` in raw `.geo.json`**! |
| Static `.geo.json` cube/bone `rotation` | `GeoModelLoader.bedrockRotationToQuat`: `rotationZYX(-rz, +ry, -rx)` | Downward **`pistol_grip`**: **POSITIVE `+rx` (`+15°..+21°`)** tilts bottom rearward (`+Z`). Downward **`trigger`**: **NEGATIVE `-rx` (`-14°..-20°`)** tilts tip forward (`-Z`). Curved rifle **`magazine`**: **NEGATIVE `-rx` (`-6°..-16°`)** curves bottom forward (`-Z`). Pistol **`magazine`**: **POSITIVE `+rx` (`+15°..+18°`)** matches grip angle! |
| Animated `.animation.json` `rotation` & `position` | `WeaponWorldRenderer`: `rotationZYX(+rz, +ry, +rx)` in raw geo space (`mirrorScale` flips X on render!) | Right-side (`-X`) bolt handle lift UP: **NEGATIVE `-rz` (`-58°..-68°`)**. Muzzle climb UP: **NEGATIVE `-rx`**; muzzle dip DOWN (low-ready/draw): **POSITIVE `+rx`**. Recoil rearward into shoulder: **POSITIVE `+dz`**. Raw-geo `+dx` moves screen-LEFT, `-dx` moves screen-RIGHT. Roll CCW (top leans left, exposing `-X` right-side bolt/ejection port): **POSITIVE `+rz`**; roll CW (top leans right, exposing `+X` left-side `bolt_catch`/magwell): **NEGATIVE `-rz`**! |

### 3. MCSP Silhouette Craft: Clean Mass + 45° Facets + Flat Alpha-Cutout Planes
- **Minimum chunky protrusions:** Never glue 25 thick rectangular bricks onto a handguard or receiver.
- **45°-rotated square cylinders:** Use ONE `45°`-Z-rotated square cube for barrels (`0.70–0.95 u`), octagonal barrel shrouds, fluted sniper bolts, suppressors, and visible staggered brass rounds (`0.42–0.55 u`) on top of magazines.
- **Flat `0.06 u` alpha-cutout planes** (`RenderTypes.entityCutout`, binary alpha `0` or `255`):
  - **M-LOK / Picatinny handguard side walls:** thin `0.06 u` plates with `alpha=0` rectangular cooling slots revealing the dark `45°`-rotated inner barrel underneath!
  - **Trigger guard + trigger silhouette:** thin `0.06 u` vertical center plane with `alpha=0` open loop (or clean slim bars + thin `0.08 u` flat selector lever on AK/SVDS).
  - **Open muzzle brake / flash hider tines & skeletonized stocks:** clean slim walls + diagonal `25°–40°` struts (never solid grey slabs).
- **Hollow `0/9` optics:** Every collimator and magnified scope MUST be an open hollow tube/hood (`add_hollow_volume` or 4 walls) with zero opaque quads crossing the rear ocular lens cone.

### 4. Strict `2.0 px/u` Uniform Pixel Art & `24–45` Curated Color Palette
- **Resolution:** **`128×128` RGBA PNG** for rifles, pistols, and optics (`256×128` only if a very long sniper + attachments needs extra UV space; **`64×64`** for standalone magazines).
- **Uniform texel density (`2.0 px/u`):** Every solid cube face (`dim > 0.15 u`) MUST use `[max(1, round(faceW * 2.0)), max(1, round(faceH * 2.0))]` (`1.8 <= p10 <= median ≈ 2.0 <= p90 <= 2.2`). **100% per-face UV** — zero box-UV stretching, zero OOB pixels. *(Exception: `0.06 u` thin alpha-cutout plates may mirror/share their cutout rectangle across their two broad faces and use a `1 px` edge strip on their `0.06 u` rim, exempted from `p90`.)*
- **Curated discrete palette (`24–45` target, hard cap `<= 48` opaque colors per gun; `12–16` per mag):**
  - Build **5–6 step hue-shifted discrete ramps** per material (crevice -> shadow -> mid-dark -> mid -> light -> bevel highlight). NEVER apply continuous random RGB noise or blurry gradients!
  - Paint **clustered 2×1 / 2×2 weathered tonal blocks**, **1 px bright top-edge bevel**, **1 px dark bottom AO**, **1 px dark screws/pins/panel seams**, **contrasting metallic controls**, and **bright golden brass rounds (`#F2BE32` / `#D6981E`)** visible on top of magazines!

### 5. Visible-Arms-First Rigging & `.sector0.json` Anchor Parity
Every firearm MUST expose the exact canonical Sector-0 bone hierarchy (`root` → `camera`, `right_arm_root`/`right_forearm`, `left_arm_root`/`left_forearm`, `weapon_root` → `weapon_body` → `receiver`, `top_cover`, `handguard`, `barrel_assembly`, `stock`, `pistol_grip`, `irons_front`, `irons_rear`, `bolt_carrier`, `charging_handle`, `trigger`, `fire_selector`, `mag_release`, `bullet_chamber`, `muzzle_point`, `eject_port`, `sight_iron_aim`, `hand_right_ik`, `hand_left_ik`, `slot_optic`, `slot_muzzle`, `slot_underbarrel`, `slot_tactical_side`, `slot_mag`, `slot_mag_extra`, plus `bolt_catch` on M4/pistols & `eject_port_flap` on M4) with `.sector0.json` 1:1 parity!
- Place `hand_right_ik` at the **exact baked rear-center of the rotated pistol grip** (never below/behind it!).
- Place `hand_left_ik` **flush on the underside of the handguard** (`Y = handguard_minY - 0.15 u`) for rifles/snipers, or centered at the **front of the pistol grip / under trigger guard** (`X = 0`, never pre-shifted laterally so `WeaponWorldRenderer` applies the single clean non-colliding cup offset!).
- Sync `.sector0.json` anchor coordinates **1:1** with `.geo.json` bone pivots (exact raw-geo X sign, zero drift!).

### 6. Visible-Arms 1P & 3P Framing Contract
See [references/rigging-framing-and-animations.md](references/rigging-framing-and-animations.md) for exact formulas:
- **Camera-anchored 1P shoulders** (`rShoulderCam`, `lShoulderCam` transformed via `invWeapon`) — NEVER offset `leftShoulder` relative to `leftFistM` (which floats the shoulder under the chin!).
- **Proportioned 1P arms** (`armThicknessScale ≈ 0.45–0.48` hip / `0.42` ADS) + raised, bold hipfire framing so **BOTH gripping hands sit cleanly inside the 70° viewport (`NDC Y ≈ -0.60..-0.76`)** and the rear buttstock never clips behind the `-0.05 m` near plane!
- **Non-colliding pistol two-hand grip:** Separate right firing wrist and left support wrist cleanly (cupped/forward-left offset `>= 0.85 × armW` with outward forearm angles) so the two arms NEVER z-fight into a fused flesh blob!
- **Bone-driven iron-sight ADS:** Align `sight_iron_aim` at per-weapon `ads_iron_eye_relief_m` (`0.24 m` rifles/DMRs, `0.26 m` snipers, `0.44 m` pistols) — NEVER hardcode `-0.22 m` for pistols!
- **3P shoulder-seated rifles & Isosceles pistols:** Seat rifle buttstocks against the right shoulder (`deltaZ ≈ 0`) so the left support arm bends naturally at the elbow (zero hyperextended clamp!), and give pistols a squared Isosceles stance instead of a bladed rifleman crouch.

### 7. Lively MCSP/Tarkov Animation Choreography for Visible Hands
Every clip is authored specifically for **visible 1P arms**:
- **Recoil into elbow & shoulder (`fire` / `fire_ads` / `fire_last_round`):** Fast punch **back into `+Z`** (`1.6–4.2 u` by caliber) + sharp muzzle rise `-X` + torsional roll `±Z` + synced `camera` kick + shoulder recoil impulse (`WeaponProceduralPhysics`), with crisp bolt/slide stroke (`Math.max` never double-stroking!).
- **Dynamic locomotion (`idle`, `walk_*`, `run_start/run_loop/run_end`):** Natural breathing drift, figure-8 walk weight transfer, assertive diagonal low-ready sprint cant with rhythmic stride bob (never frozen cardboard!).
- **Tactile reloads (`reload_tactical`, `reload_empty`) & `bolt_cycle`:**
  - Cant the gun **`22°–38°`** so the magwell, golden rounds on the fresh mag, and gripping hands stay hero-framed!
  - **Single-mag invariant:** `slot_mag` and `slot_mag_extra` MUST NEVER both have `scale > 0.05` at any timestamp `t` (use exact stepped off-screen handoff keys!).
  - Fast, weighted Tarkov cadence: release → sharp pull out → off-screen pouch swap → crisp insert → decisive bottom slap (`reload_tactical`) → bolt release / charging handle / upward `-58°` bolt lift (`reload_empty` / `bolt_cycle`) with `sound_effects` pinned 1:1 to every physical beat!

### 8. Blockbench MCP `0.4.1` Native Workflow
Follow [references/blockbench-mcp-pipeline.md](references/blockbench-mcp-pipeline.md):
1. Open/build in a NEW tab (NEVER touch or close user's existing tabs!).
2. Run `check_model` → fix every z-fight / floating / hidden / OOB UV issue.
3. Capture `screenshot_views` (`front_right`, `left`, `right`, `back`, `top`) and inspect EVERY PNG via `read_file`.
4. Run `analyze_animation({ animation, hz: 40, exclusive_scale_pairs: [["slot_mag", "slot_mag_extra"]] })` → **0 defects** (`velocity_spike`, `dual_visible_overlap`, `unclosed_rest_pose`, `uneven_catmullrom_spacing`, `sound_effect_out_of_bounds`).
5. Run `preview_animation({ contact_sheet: true, frames: 8, views: ["first_person", "left"], proxies: [...] })` with arm/mag proxies → inspect EVERY PNG via `read_file`.
6. Close ONLY your own temporary tab (`close_project`).

### 9. Mandatory Verification & Dual-Client GPU QA Gate
Never declare a weapon done from Blockbench alone:
1. Run Python math audit (exact `2.0 px/u` texel density, palette count `<= 50`, binary alpha, zero inverted grip/trigger/mag rotations, zero dual-mag overlap, `.sector0.json` == `.geo.json` parity).
2. Run `.\gradlew.bat test build --console=plain` (100% green) and `cargo test --workspace` (if catalog/Rust touched).
3. Run Dual-Client `sector0-qa` + `qa_filmstrip` (`actor` 1P + `cam` 3P) capturing **idle 1P+3P, ADS (irons + optic), fire/recoil/bolt-cycle, and reload** for every changed weapon → inspect EVERY PNG via `read_file` → stop all QA instances cleanly!

### 10. Original Assets Only
Study reference mods (MCSP, TaCZ) strictly for proportions, texel density, silhouette discipline, and animation pacing. Author **100% original Sector-0 geometry, pixel-art textures, and animations**.

---

## Quick Reference: Common Mistakes & Fixes

| Symptom | Root Cause | Fix |
|---|---|---|
| Grip leans forward like a reverse banana | Negative `rx` on `.geo.json` grip (`GeoModelLoader` negates `rx`) | Use **positive `+15°..+21°`** `rx` on `pistol_grip` & pistol mags; **negative `-14°..-20°`** on `trigger` & curved rifle mags |
| AWM/sniper bolt handle swings DOWN into trigger guard | Positive `+58°` Z in `.animation.json` on `-X` handle | Use **negative `-58°..-68°`** Z rotation to lift bolt knob UP (`+Y`) |
| Weapon looks like a skinny toothpick in giant hands | Literal thin CAD width (`1.0 u`) + `armThicknessScale = 0.65` (`16.3 cm`) | Widen gun cross-sections (`2.1–2.4 u` rifles, `1.6–2.0 u` pistols) + scale 1P arms to `0.45–0.48` |
| Right hand cropped off bottom edge; left shoulder under chin | Low `hipY = -0.178` + `leftShoulder` offset from `leftFistM` | Raise `hipY` so `rightFist NDC Y ≈ -0.65`; anchor BOTH 1P shoulders in camera space |
| Pistol hands smash together into one z-fighting block | Right & left fists `< 5 cm` apart with `16–25 cm` arms | Cup left wrist lower-forward-left (`>= 0.85 × armW` separation) + outward angled support forearm |
| Muddy, noisy, "plastic" texture | `4 px/u` + 400 random RGB noise shades | Strict **`2.0 px/u`** on `128×128`, **`24–45` discrete palette colors**, clustered 2×2 dither + 1px bevels/seams |
| Chunky cluttered handguard / solid grey trigger guard | Stacking thick 3D cubes instead of cutout planes | `0.06 u` flat alpha-cutout plates (`alpha=0`) over a `45°`-rotated dark inner barrel |
| Slide/bolt double-strokes on fire & snaps on last round | `prev.dz() + boltZ` sums clip travel with procedural `boltKickU` | Always combine with `Math.max(prev.dz(), boltZ)` |
| Old texture shown in Blockbench after regeneration | Electron caches texture bytes by absolute path | Verify disk PNG mathematically or load under a fresh path / restart reload |

## Detailed References
- [references/modeling-and-pixel-art.md](references/modeling-and-pixel-art.md) — Exact 6-class dimension blueprints, 45°/alpha-cutout geometry recipes, `2.0 px/u` UV packer, and curated discrete color palettes.
- [references/rigging-framing-and-animations.md](references/rigging-framing-and-animations.md) — Bone hierarchy, `.sector0.json` parity, visible-arms 1P/3P framing formulas, and complete MCSP/Tarkov animation choreography tables.
- [references/blockbench-mcp-pipeline.md](references/blockbench-mcp-pipeline.md) — Step-by-step Blockbench MCP `0.4.1` tool calls, proxy previews, `analyze_animation` gates, and automated verification checklist.
