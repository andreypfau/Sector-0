# Firearms Core, Modular Attachments, Mag-Packing Minigame, Tactical Posture (`Z`), VFX & Physical Acoustics Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build `Sector-0`'s complete infantry firearms platform — Blockbench `geckolib_model` assets for `ak12_2023` and `m4a1_block2` plus 17 modular attachments/magazines and 4 ammo-box/cartridge assets, pure Rust simulation crate `crates/sector0_weapons`, `sector0:v1` protocol `0x30..0x39`, server-authoritative ballistics/ricochets/wall-penetration/anti-dupe, 1P/3P diegetic attachment swapping (`H`/`F`), tactile 3D magazine-packing minigame, wall-obstruction & prone crawling (`Z`), Tarkov-style blinding flashlight & infantry NVG (`K`), and physically delayed acoustics (`343 m/s`).

**Architecture:** Modular `.geo.json` attachments bind to canonical anchor bones (`slot_optic`, `slot_muzzle`, `slot_underbarrel`, `slot_tactical_side`, `slot_mag`) on base rifles (`32 u = 1 m`, rendered 1:1 in world). Pure simulation lives in `crates/sector0_weapons` (consuming `sector0_ballistics`, `sector0_medical`, `sector0_data`, zero `bevy`/`mcrs` deps), synchronized via big-endian lockstep `0x30..0x39` over `sector0:v1`. Client rendering reuses `EquipmentWorldRenderer` patterns, `ShellCasingPool`, `MuzzleBlastPool`, `Sector0ShaderBridge`, `MedicalCalloutRenderer`/`MedicalInspectionPipRenderer` (from merged `feat/immersive-medical`), and adds standalone `weapon_fx.json` (`WeaponFxData` `96`-byte UBO) plus `DelayedAcousticQueue` & small-arms `SupersonicCrackSolver`.

**Tech Stack:** Rust (`edition = 2024`, `nightly-2026-09-02`, Bevy ECS `0.20.1`, `mcrs` rev `0a84dab7ddbb3b2763d9673f8f84b671002da808`), Java 25 / Fabric Loom (`MC 26.4-snapshot-7`, RenderPearl PiP, GLSL 330 `std140`), Bedrock `geckolib_model` (`1.12.0`) via Blockbench MCP (`box_uv: false`), JUnit 5, `sector0-qa` MCP.

**Spec:** [docs/superpowers/specs/2026-12-08-firearms-core-and-tactical-posture-design.md](../specs/2026-12-08-firearms-core-and-tactical-posture-design.md)

## Global Constraints

- **Base branch dependency:** Code Phases 2–6 branch on top of merged `feat/immersive-medical` (directly wiring `armor_hook`, `WeaponHandlingModifiers`, `resolve_anatomical_hit`, `MedicalCalloutRenderer`, `MedicalInspectionPipRenderer`, 7-zone `RagdollNpc`, and `ConcussionController.addAcousticMild`). Phase 1 (Blockbench 3D models) is independent and executes only when Blockbench `127.0.0.1:8787` is free of other agents.
- **Crate isolation & safety:** `crates/sector0_weapons` and `crates/sector0_protocol` MUST NOT depend on `bevy`, `tokio`, or `mcrs_*`. Zero `unwrap()`, `expect()`, `panic!()`, or unchecked indexing outside `#[cfg(test)]`; validate every `f32`/`f64` for finiteness.
- **No `mcrs` fork:** Prone pose (`0.6` block hitbox) uses `mcrs_minecraft_pose` (`EntityPose::Swimming`) + ECS movement/ceiling checks without patching `mcrs`.
- **Protocol `sector0:v1` isolation:** Strict Rust ↔ Java big-endian lockstep; reserve `0x01..0x2C` untouched; use `0x30..0x35` (Client) and `0x30..0x37` (Server) exclusively.
- **Shaders & anti-cheat:** Never modify `Sector0ShaderData` (`57 vec4`) or `MedicalFxData` (`2 vec4`). `weapon_fx.json` uses standalone `WeaponFxData` (`6 vec4 = 96` bytes), runs unconditionally even at `ShaderTier.OFF` (only when any uniform `> 0.002`), yields to Iris with a 2D HUD glare fallback, uses `HeadlightProjector`-style raster light fallback at `ShaderTier.OFF`, and chains `nvg.json → weapon_fx.json` on foot with depth-reconstructed IR/flashlight spots.
- **Blockbench 3D standards:** `geckolib_model` (`1.12.0`), cubes + rotated groups only (never `add_mesh`), muzzle strictly `-Z`, right `+X`, scale `32 u = 1 m` (world render `1:1`), `box_uv: false` per-face shelf-packed UVs, `transparentPixels === 0` on opaque textures (glass lenses on separate `*_glass.png` blend texture), `0` Z-fighting, `0` hidden cubes, `0` collapsed UVs.
- **Hardcore HUD & conflict-free keys:** Crosshair hidden in both hipfire and ADS while holding a firearm (slot marker only in `H` customize mode); zero persistent numeric ammo HUD; `LCtrl` = hold breath, `LShift` = crouch / prone-to-crouch, `Z` = prone, `U`/`Shift+U` = tactical device (`T` stays vanilla chat), `K` = infantry NVG, `J` = mag check, `H`/`F`/`Shift+F` = diegetic customize.
- **Deferred wear hook:** Include `WeaponWearState` (all integrity fields `1.0`, `shots_fired_total` incremented) with zero jams/degradation until Hangar phase.
- **Git safety:** Dedicated feature branch/worktree (`feat/firearms-core`); stage only task files (never `git add -A`).

## Review Focus

1. **Atomic anti-dupe under mid-session tampering/drop/disconnect/spoof (`MagPackSession` & `WeaponAttachSwap`):** Dropping (`Q`), moving, or sending `< 320 ms` rapid `LoadOne` packets during `MagPackSession` (or swapping an attachment when inventory is full) must preserve `box_count + mag_rounds.len()` strictly and allow in-place slot exchange on full inventory — pinned in Task 5 & Task 8.
2. **Server-side wall-clipping shot exploit (`WallObstruction`):** Sending a forged `WeaponFireRequest` whose `muzzle_world` pokes across a 1-block concrete wall (e.g. `ak12_2023 + suppressor`, `L_eff = 1.05 m`) must be rejected or clamped before the wall by the server `eye_pos -> muzzle_world` raycast and retracted visually in 1P/3P — pinned in Task 6, Task 9, & Task 11.
3. **Prone ceiling trap, rear-wall leg clipping & horizontal anatomical hitbox (`PlayerStance::Prone`):** Attempting to stand/crouch under a `< 1.50 m` ceiling refuses rise; lying facing away from a wall pushes the body forward so rear legs (`0.95 m`) never poke through; shooting a prone player head-on hits `Head`/`Arms`/`Thorax` before `Stomach`/`Legs` — pinned in Task 6 & Task 9.
4. **Subsonic vs supersonic flyby acoustics & ricochet loop cap:** `5.45 УС` (`303 m/s`) passing `1.0 m` from a listener produces zero supersonic crack (only Doppler subsonic whiz); `5.45 БС` (`830 m/s`) at `170 m` plays Mach-cone crack (`~0.21 s`) before the delayed muzzle report (`~0.50 s`); corner ricochets terminate cleanly at `max_bounces = 2` with finite velocity — pinned in Task 4 & Task 14.
5. **Anti-cheat flashlight blinding across `ShaderTier.OFF`, Iris, and Infantry `NVG` (`K`):** Disabling cinema shaders or enabling Iris must never eliminate enemy flashlight blinding glare; enabling infantry `NVG` must apply `2.5×` glare boost, reveal `PEQ-15`/`Перст-4` IR beams/illuminator while keeping them invisible (`alpha = 0`) to naked eye, and illuminate rooms via `weapon_fx.json` — pinned in Task 13 & Task 15.

---

## File Structure Overview

- **3D Blockbench Assets (`assets/weapons/`):**
  - `ak12_2023/{ak12_2023.bbmodel,ak12_2023.geo.json,ak12_2023.animation.json,ak12_2023.png,ak12_2023.sector0.json}`
  - `m4a1_block2/{m4a1_block2.bbmodel,m4a1_block2.geo.json,m4a1_block2.animation.json,m4a1_block2.png,m4a1_block2.sector0.json}`
  - `attachments/<17 ids>/` (`optic_1p87`, `optic_eotech_exps3`, `optic_1p78_kashtan`, `optic_acog_ta31`, `muzzle_ak12_brake`, `muzzle_ak12_suppressor`, `muzzle_m4_sf3p`, `muzzle_socom556_rc2`, `grip_rk1_vert`, `grip_afg2_angled`, `tac_perst4`, `tac_peq15`, `tac_klesh2ps`, `mag_ak12_30`, `mag_ak_6l31_60`, `mag_pmag_30`, `mag_surefire_60`)
  - `ammo/{ammo_box_545,ammo_box_556,cartridge_545,cartridge_556}/`
  - `weapons_catalog.json` (shared ammo & attachment specs loaded by Rust & Java)
- **Pure Rust Simulation (`crates/sector0_weapons/`):**
  - `Cargo.toml`, `src/lib.rs`, `src/spec.rs`, `src/ballistics.rs`, `src/recoil.rs`, `src/magazine.rs`, `src/stance.rs`, `src/obstruction.rs`, `tests/{ballistics_and_ricochet.rs,mag_pack_anti_dupe.rs,stance_and_recoil.rs}`.
- **Lockstep Protocol:** `crates/sector0_protocol/src/{limits,messages,codec}.rs` ↔ `client/.../protocol/{Sector0Limits,Sector0Messages,Sector0Codec}.java`, tests in `wire_roundtrip.rs` & `Sector0CodecTest.java`.
- **Rust Server (`crates/sector0_server/src/`):** `weapon_items.rs` (new), `weapon_plugin.rs` (new), `equipment_items.rs`, `ballistics_plugin.rs`, `commands.rs`, `lib.rs`.
- **Java Client (`client/src/main/java/com/sector0/client/`):**
  - `weapon/`: `WeaponAssetRegistry.java`, `WeaponSpecLoader.java`, `WeaponClientState.java`, `WeaponProceduralPhysics.java`, `WeaponWorldRenderer.java`, `WeaponCalloutRenderer.java`, `WeaponShaderBridge.java`, `FlashlightGlareSolver.java`, `WeaponOpticReticleRenderer.java`.
  - `weapon/ui/`: `MagPackingPipRenderer.java`, `MagPackingScreen.java`.
  - `audio/` & `vfx/`: `DelayedAcousticQueue.java` (new), `SupersonicCrackSolver.java`, `Sector0AudioEngine.java`, `ShellCasingPool.java`, `MuzzleBlastPool.java`, `Sector0VfxRenderer.java`, `DecalTextureAtlas.java`.
  - `input/`, `hud/`, `mixin/`, `render/`: `Sector0Keybinds.java`, `HudMixin.java`, `CameraMixin.java`, `KeyboardInputMixin.java`, `AvatarRendererMixin.java`, `GameRendererMixin.java`, `PostPassMixin.java`, `HeadlightProjector.java`, `Sector0ClientMod.java`.
- **Client Resources (`client/src/main/resources/assets/sector0/`):**
  - `shaders/post/s0_weapon_fx.fsh`, `post_effect/weapon_fx.json`, `textures/vfx/{reticle_1p87,reticle_eotech,reticle_1p78,reticle_acog,glare_starburst,bullet_hole_stone,bullet_hole_metal,bullet_hole_wood}.png`, `items/`, `models/item/`, `textures/item/`, `sounds/weapon/*`, `sounds.json`, `lang/{en_us,ru_ru}.json`.

---

## Phase 1: Blockbench 3D Models & Asset Pipeline (Run Once Blockbench `127.0.0.1:8787` Is Free)

### Task 1: Build Flagship Rifle Models (`ak12_2023` & `m4a1_block2`) in Blockbench MCP

**Files:**
- Create: `assets/weapons/ak12_2023/{ak12_2023.bbmodel,ak12_2023.geo.json,ak12_2023.animation.json,ak12_2023.png,ak12_2023.sector0.json}`
- Create: `assets/weapons/m4a1_block2/{m4a1_block2.bbmodel,m4a1_block2.geo.json,m4a1_block2.animation.json,m4a1_block2.png,m4a1_block2.sector0.json}`

**Interfaces:**
- Consumes: `modeling-military-blockbench` & `blockbench-mcp-modeling` MCP pipeline; canonical bone tree & palette from Spec §8.1–§8.2.
- Produces:
  - Both `.geo.json` files exporting canonical bones: `root`, `weapon_body`, `receiver`, `top_cover`, `handguard`, `barrel_assembly`, `stock`, `pistol_grip`, `irons_front`, `irons_rear`, `bolt_carrier`, `charging_handle`, `eject_port_flap` (M4), `trigger`, `fire_selector`, `mag_release`, `bolt_catch` (M4), `hand_right_ik`, `hand_left_ik`, `muzzle_point`, `eject_port`, `slot_optic`, `slot_muzzle`, `slot_underbarrel`, `slot_tactical_side`, `slot_mag`.
  - Both `.animation.json` files exporting keyframe clips: `equip`, `idle`, `ads_in`, `fire`, `fire_last_round`, `reload_tactical`, `reload_dry`, `mag_check`, `fire_mode_switch`, `inspect_customize`, `tactical_toggle`.

- [ ] **Step 1: Verify Blockbench MCP availability and gather multi-view references**

Call `get_status` (only after user confirms the other agent finished!). Call `find_references` for `AK-12 2023 6P70M rifle side view` and `M4A1 SOPMOD Block II Daniel Defense RIS II side view`; load 3–4 orthographic/3-quarter angles per rifle and `zoom_reference` on receiver, Picatinny rails, gas block, and stock.

- [ ] **Step 2: Model `ak12_2023` (`32 u = 1 m`, `160–220` cubes) and pass all geometry/UV gates**

Create `geckolib_model` project (`32 u/m`, total length `30.24 u` = `0.945 m`, muzzle strictly `-Z`). Build full bone tree (§8.2) using `add_groups` + `add_cubes` / `add_cylinder` / `add_hollow_volume` / `generate_array` (Picatinny slots, handguard vents, ribbed top cover, 2023 ambidextrous selector, telescoping stock). Pack per-face UVs (`box_uv: false`, `>= 1 px` per face, `2 px` margin, `1 px` bleed, `alpha = 255` solid backdrop) and paint parkerized gunmetal `#232629/#2E3236/#3D4248` with edge wear `#5A6068` and matte polymer `#1D1F22`.
Run: `audit_complexity`, `check_model`, `check_sides`, and the Spec UV/Alpha audit script (`transparentPixels === 0`, `collapsedCount === 0`, `alphaHoleCount === 0`), then visually inspect close-up screenshots (receiver/ejection port, handguard/muzzle, stock/pistol grip) via `set_camera_angle` + `screenshot` + `read_file`. Fix any seam/flicker, author keyframe animations in `.animation.json`, sync `tex.source`, and export `.bbmodel`, `.geo.json`, `.animation.json`, `.png`, plus `ak12_2023.sector0.json`.

- [ ] **Step 3: Model `m4a1_block2` (`32 u = 1 m`, `160–220` cubes) and pass all geometry/UV gates**

Repeat Step 2 for `m4a1_block2` (total length `26.82 u` = `0.838 m`, muzzle `-Z`): forged upper/lower with brass deflector & dust cover (`eject_port_flap`), FDE Daniel Defense RIS II rail (`#7D6A52/#665540/#927E64`), folding `irons_front`/`irons_rear`, rear T-charging handle, left-side `bolt_catch`, SOPMOD Crane stock. Run all automated gates + oblique close-ups (`read_file`), author animations (`reload_dry` with bolt-catch slap!), and export all 5 files.

- [ ] **Step 4: Commit flagship rifle assets**

```powershell
git add assets/weapons/ak12_2023 assets/weapons/m4a1_block2
git commit -m "assets: add Blockbench geckolib models and animations for AK-12 (2023) and M4A1 Block II"
```

---

### Task 2: Build 17 Modular Attachment & Magazine Models + 4 Ammo-Box/Cartridge Assets in Blockbench MCP

**Files:**
- Create: `assets/weapons/attachments/<id>/{<id>.bbmodel,<id>.geo.json,<id>.png}` (+ `<id>_glass.png` for optics/flashlights/windowed mags) for all 17 IDs in Spec §8.3:
  - Optics (4): `optic_1p87`, `optic_eotech_exps3`, `optic_1p78_kashtan`, `optic_acog_ta31`
  - Muzzles (4): `muzzle_ak12_brake`, `muzzle_ak12_suppressor`, `muzzle_m4_sf3p`, `muzzle_socom556_rc2`
  - Grips (2): `grip_rk1_vert`, `grip_afg2_angled`
  - Tactical (3): `tac_perst4`, `tac_peq15`, `tac_klesh2ps`
  - Magazines (4): `mag_ak12_30`, `mag_ak_6l31_60`, `mag_pmag_30`, `mag_surefire_60`
- Create: `assets/weapons/ammo/{ammo_box_545,ammo_box_556,cartridge_545,cartridge_556}/`
- Create: `assets/weapons/weapons_catalog.json`

**Interfaces:**
- Consumes: Anchor coordinates (`slot_*`) exported in Task 1's `ak12_2023.sector0.json` and `m4a1_block2.sector0.json`.
- Produces:
  - Every attachment rooted at `[0, 0, 0]` matching its rail/thread contact origin, oriented strictly `-Z` forward, `32 u = 1 m`.
  - Optics expose `reticle_plane` + `eye_anchor` bone; muzzles expose `muzzle_tip`; grips expose `hand_left_ik`; tacticals expose `laser_emitter` and/or `light_emitter`; mags expose `follower`, `feed_lips`, `round_top_1`, `round_top_2`; ammo boxes expose hinged `box_lid` (pivot at rear crease for `-115°` open) and `tray_divider`; cartridges expose `casing` and `bullet_tip`.
  - `assets/weapons/weapons_catalog.json`: canonical JSON tables of all 7 ammo defs (§3.2), 17 attachment defs (§3.3), and 2 weapon defs (§3.1).

- [ ] **Step 1: Build and verify Optics (4) & Muzzles (4) in Blockbench MCP**

Follow `modeling-military-blockbench` (references first, `32 u = 1 m`, `box_uv: false`, separate `*_glass.png` blend texture for lenses, `0` Z-fighting, `0` collapsed UVs, close-up visual check via `read_file`). Ensure `muzzle_ak12_suppressor` places `muzzle_tip` at `z = -6.08 u` (`+0.19 m`) and `muzzle_socom556_rc2` at `z = -5.12 u` (`+0.16 m`).

- [ ] **Step 2: Build and verify Grips (2) & Tactical Blocks (3) in Blockbench MCP**

Build `grip_rk1_vert`, `grip_afg2_angled`, `tac_perst4` (black body), `tac_peq15` (FDE body + IR illuminator bezel), `tac_klesh2ps` (offset flashlight bezel + glass lens). Pass all UV/alpha/Z-fight gates and close-up inspections.

- [ ] **Step 3: Build and verify Magazines (4) & Ammo Boxes / Cartridges (4) in Blockbench MCP**

Build `mag_ak12_30` (4 side witness windows), `mag_ak_6l31_60`, `mag_pmag_30` (side window + orange `spring_marker`), `mag_surefire_60`, `ammo_box_545` (Soviet/RU cardboard pack with hinged `box_lid`), `ammo_box_556` (NATO cardboard pack with hinged `box_lid`), `cartridge_545` (lacquered steel), `cartridge_556` (brass). Verify `follower` slides cleanly along the mag interior without Z-fighting.

- [ ] **Step 4: Author `assets/weapons/weapons_catalog.json` and wire `client/build.gradle` resource copy**

Copy `assets/weapons/**` (excluding `**/*.bbmodel`) into `assets/sector0/weapon_models/` in `client/build.gradle` alongside existing `assets/vehicles` and `assets/medical` copy tasks.

- [ ] **Step 5: Commit modular attachments, ammo assets, and catalog**

```powershell
git add assets/weapons/attachments assets/weapons/ammo assets/weapons/weapons_catalog.json client/build.gradle
git commit -m "assets: add 17 modular weapon attachments/magazines, ammo boxes, and weapons_catalog.json"
```

---

### Task 3: Author Weapon Item Icons, Reticle Textures, Bullet-Hole Decals & Audio Assets

**Files:**
- Create: `client/src/main/resources/assets/sector0/textures/vfx/{reticle_1p87,reticle_eotech,reticle_1p78,reticle_acog,glare_starburst,bullet_hole_stone,bullet_hole_metal,bullet_hole_wood}.png`
- Create: `client/src/main/resources/assets/sector0/{items,models/item,textures/item}/` for rifles, attachments, mags, and ammo boxes (16×16 / 32×32 pixel-art icons for hotbar & diegetic callout mini-icons)
- Create: `client/src/main/resources/assets/sector0/sounds/weapon/*.ogg` (`44100 Hz` mono Vorbis, `-16 LUFS`)
- Modify: `client/src/main/resources/assets/sector0/sounds.json`
- Modify: `client/src/main/resources/assets/sector0/lang/{en_us,ru_ru}.json`

**Interfaces:**
- Produces: Sound event keys (`weapon.ak12_shot_{near,mid,far,suppressed,muffled}`, `weapon.m4a1_shot_{near,mid,far,suppressed,muffled}`, `weapon.shot_tail_{indoor,outdoor}`, `weapon.bullet_crack_{near,mid}`, `weapon.bullet_whiz_subsonic`, `weapon.ricochet_{metal,stone}`, `weapon.bolt_clack`, `weapon.mag_{out,in,check,load_click}`, `weapon.ak_bolt_rack`, `weapon.m4_bolt_release`, `weapon.bolt_lock_m4`, `weapon.dry_fire`, `weapon.selector_click`, `weapon.attach_{detach,click}`, `weapon.ammo_box_open`, `weapon.barrel_bump`, `weapon.rest_touch`, `weapon.tactical_switch`, `weapon.casing_{545,556}_bounce`, `player.prone_drop`, `player.crawl_{dirt,stone,metal}`) and localized Russian/English names for all items, slots, callout strings, and keybinds.

- [ ] **Step 1: Generate crisp pixel-art reticle, starburst glare, bullet-hole decal, and item-icon PNGs**

All textures strictly pixel-art (`NEAREST`), transparent backgrounds where needed for overlays/reticles; reticle BDC ticks calibrated to `5.45`/`5.56` drop from Spec §3.2 (`100–600 m`).

- [ ] **Step 2: Generate & register all mono `44100 Hz` `-16 LUFS` weapon/acoustic `.ogg` sounds in `sounds.json` and translations in `lang/{en_us,ru_ru}.json`**

- [ ] **Step 3: Verify JSON validity and Gradle resource processing**

Run: `cd client; .\gradlew.bat processResources --no-daemon`
Expected: `BUILD SUCCESSFUL` with zero malformed JSON warnings.

- [ ] **Step 4: Commit resource textures, audio, and localization**

```powershell
git add client/src/main/resources/assets/sector0
git commit -m "assets: add weapon reticles, decals, item icons, acoustic SFX, and ru/en localization"
```

---

## Phase 2: Pure Rust Simulation Crate (`crates/sector0_weapons`) & Wire Protocol (`0x30..0x39`)

### Task 4: Create `crates/sector0_weapons` — Specs, Ballistics, Voxel Penetration & Ricochet Solver

**Files:**
- Modify: `Cargo.toml` (add `"crates/sector0_weapons"` member + workspace dependency)
- Create: `crates/sector0_weapons/Cargo.toml` (deps: `glam`, `serde`, `serde_json`, `thiserror`, `sector0_data`, `sector0_ballistics`, `sector0_medical` — NO `bevy`/`tokio`/`mcrs_*`)
- Create: `crates/sector0_weapons/src/{lib.rs,spec.rs,ballistics.rs}`
- Test: `crates/sector0_weapons/tests/ballistics_and_ricochet.rs`

**Interfaces:**
- Consumes: `sector0_ballistics::projectile::ProjectileState`, `sector0_medical::armor_hook::BallisticHitInput`.
- Produces:
  - `WeaponWearState { barrel_integrity_01: f32, bolt_integrity_01: f32, gas_block_01: f32, shots_fired_total: u32 }` (`Default` = `1.0, 1.0, 1.0, 0`).
  - `WeaponCatalog`, `WeaponDef`, `AmmoDef`, `AttachmentDef`, `AttachSlotKind { Optic, Muzzle, Underbarrel, TacticalSide, Mag }`, `FireMode { Semi, Auto }`, `TacticalMode { Off, LaserVis, LaserIr, Flashlight, FlashlightLaser, IrFlood }`, `WeaponCatalog::load_from_json(str) -> Result<Self, WeaponError>`.
  - `VoxelMaterialClass { Glass, Foliage, Wood, DirtSand, BrickPlaster, StoneConcrete, MetalArmor, Water }`.
  - `BulletFlightState { proj: ProjectileState, ammo_id: u8, initial_speed_mps: f32, bounces_used: u8, traveled_m: f32 }`.
  - `effective_terminal_stats(ammo: &AmmoDef, current_speed_mps: f32) -> (f32 /*flesh_dmg*/, f32 /*pen_power*/)` using $k_v^{1.15}$ and $k_v^{1.35}$.
  - `MaterialImpactOutcome { Stopped, Ricochet { new_vel: DVec3, damage_mult: f32, pen_mult: f32, bleed_mult: f32 }, Penetrated { exit_vel: DVec3, remaining_pen: f32, break_block: bool } }`.
  - `resolve_voxel_impact(bullet: &mut BulletFlightState, ammo: &AmmoDef, material: VoxelMaterialClass, normal: DVec3, chord_m: f32, rng_u01: f32, rng_cone_xy: [f32; 2]) -> MaterialImpactOutcome` (enforces `max_bounces = 2`, exact table from Spec §4.2).
  - `to_medical_hit_input(bullet: &BulletFlightState, ammo: &AmmoDef, zone: BodyZone, surface_side: u8, u: f32, v: f32) -> BallisticHitInput`.

- [ ] **Step 1: Write failing tests in `crates/sector0_weapons/tests/ballistics_and_ricochet.rs`**

Pin exact Spec §3.2 & §4.2 values + Review Focus #4:
- `catalog_loads_both_rifles_7_ammo_types_and_17_attachments` (verifies `ak12_2023` `650 RPM`, `has_bolt_hold_open == false`, `base_barrel_len_m == 0.86`; `m4a1_block2` `800 RPM`, `has_bolt_hold_open == true`, `base_barrel_len_m == 0.78`; `545_us` `muzzle_velocity_mps == 303.0`, `supersonic == false`).
- `energy_and_pen_decay_at_300m`: `545_pp` at `k_v = 0.68` yields `dmg ≈ 29.5` and `pen ≈ 20.2`.
- `grazing_concrete_and_steel_ricochet_and_cap_at_2_bounces`: `10°` grazing hit on `StoneConcrete` (`< 20°`) and `18°` on `MetalArmor` (`< 28°`) return `Ricochet` with finite deflected velocity (`0.58..0.72×` speed), `bleed_mult == 1.25`; 3rd impact after `bounces_used == 2` MUST return `Stopped` (never infinite loop!).
- `wood_penetration_vs_concrete_stop_and_glass_shatter`: `545_bs` (`pen 51`) penetrates `0.4 m` `Wood` (`Penetrated`), stops in `1.0 m` `StoneConcrete` (`Stopped`), and breaks `0.1 m` `Glass` (`break_block == true`, `~0.92×` speed).
- `non_finite_inputs_return_stopped_without_panic`: `NaN` normal or `chord_m` safely returns `Stopped`.

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p sector0_weapons --test ballistics_and_ricochet`
Expected: FAIL (crate not yet created).

- [ ] **Step 3: Implement `crates/sector0_weapons/Cargo.toml`, `spec.rs`, `ballistics.rs`, and `lib.rs`**

Wire `assets/weapons/weapons_catalog.json` loader + validation (finite floats, positive RPM/velocities, valid slot interfaces), `WeaponWearState`, `resolve_voxel_impact` implementing the exact 8-material table and grazing angle formula from Spec §4.2, and `to_medical_hit_input`.

- [ ] **Step 4: Run tests and clippy**

Run: `cargo test -p sector0_weapons --test ballistics_and_ricochet; cargo clippy -p sector0_weapons --all-targets -- -D warnings`
Expected: PASS, 0 warnings.

- [ ] **Step 5: Commit**

```powershell
git add Cargo.toml crates/sector0_weapons
git commit -m "feat(weapons): add pure sector0_weapons crate with specs, ballistics, penetration, and ricochets"
```

---

### Task 5: LIFO Magazines, Attachment Compatibility & Anti-Dupe Packing Session (`magazine.rs`)

**Files:**
- Create: `crates/sector0_weapons/src/magazine.rs`
- Modify: `crates/sector0_weapons/src/lib.rs`
- Test: `crates/sector0_weapons/tests/mag_pack_anti_dupe.rs`

**Interfaces:**
- Consumes: `WeaponCatalog`, `AttachSlotKind`, `WeaponWearState` from Task 4.
- Produces:
  - `MAX_MAG_CAPACITY: usize = 60`, `MIN_PACK_STEP_MS: u64 = 320`.
  - `MagazineStack { mag_id: String, capacity: u8, rounds: Vec<u8> }` with `push_round`, `pop_round`, `fill_ratio_01`, `verbal_estimate_key() -> &'static str` (`"full" | "over_half" | "about_half" | "under_half" | "almost_empty" | "empty"`).
  - `AmmoBoxStack { ammo_id: u8, count: u8, capacity: u8 }`.
  - `WeaponInstanceState` (chamber ammo, `MagazineStack`, equipped 5-slot attachment IDs, `FireMode`, `TacticalMode`, `bolt_locked_open`, `heat_01`, `wear: WeaponWearState`) with `effective_barrel_len_m`, `effective_stats`, `cycle_fire_shot(now_ms, rpm) -> Result<FiredRound, FireReject>`, `apply_reload(new_mag: MagazineStack, dry: bool) -> MagazineStack`, `validate_attach_swap(catalog, slot, new_att_id) -> Result<(), SwapReject>`.
  - `ActiveMagPackSession { mag_slot: u8, box_slot: u8, mag_nonce: u64, box_nonce: u64, last_commit_ms: u64 }` with `try_load_one(now_ms, cur_mag_nonce, cur_box_nonce, mag, box_stack) -> Result<u8, PackReject>` and `try_unload_one(...)`.

- [ ] **Step 1: Write failing tests in `crates/sector0_weapons/tests/mag_pack_anti_dupe.rs`**

Pin Spec §3.1, §6.1, §6.2 & Review Focus #1:
- `mixed_lifo_load_fires_last_loaded_first`: pushing `[545_t, 545_t, 545_bs]` pops `545_bs` first, then `545_t`, `545_t`.
- `ak12_vs_m4_bolt_lock_and_plus_one_chamber`: emptying `m4a1_block2` sets `bolt_locked_open = true`, emptying `ak12_2023` leaves `bolt_locked_open = false`; tactical reload preserves `+1` in chamber (`30 + 1`).
- `anti_dupe_pack_session_preserves_total_rounds_under_tampering_and_fast_spoof`:
  - Commit at `dt = 100 ms < 320 ms` returns `Err(PackReject::TooFast)` with `box + mag` unchanged.
  - Changing `mag_nonce` or `box_nonce` (simulating slot move/drop/swap) returns `Err(PackReject::SlotTampered)` and terminates session with `box + mag` strictly invariant.
  - Loading until `mag.len() == capacity` or `box.count == 0` stops cleanly at exact boundary with zero overflow/underflow.
- `attach_swap_validates_mount_interface_and_updates_barrel_length`: mounting `muzzle_ak12_suppressor` on `m4a1_block2` fails (`IncompatibleInterface`); mounting on `ak12_2023` succeeds and changes `effective_barrel_len_m` from `0.86` to `1.05`.

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p sector0_weapons --test mag_pack_anti_dupe`
Expected: FAIL (missing `magazine` module).

- [ ] **Step 3: Implement `crates/sector0_weapons/src/magazine.rs` and export in `lib.rs`**

Implement all types and pure state transitions with zero panics and strict capacity/nonce/rate checks.

- [ ] **Step 4: Run tests and clippy**

Run: `cargo test -p sector0_weapons --test mag_pack_anti_dupe; cargo clippy -p sector0_weapons --all-targets -- -D warnings`
Expected: PASS, 0 warnings.

- [ ] **Step 5: Commit**

```powershell
git add crates/sector0_weapons/src/magazine.rs crates/sector0_weapons/src/lib.rs crates/sector0_weapons/tests/mag_pack_anti_dupe.rs
git commit -m "feat(weapons): add LIFO magazines, attachment validation, and zero-dupe packing session"
```

---

### Task 6: 3-Layer Recoil, Heat, Tactical Stance (`Z` Prone + Horizontal Hitbox) & Wall Obstruction (`recoil.rs`, `stance.rs`, `obstruction.rs`)

**Files:**
- Create: `crates/sector0_weapons/src/{recoil.rs,stance.rs,obstruction.rs}`
- Modify: `crates/sector0_weapons/src/lib.rs`
- Test: `crates/sector0_weapons/tests/stance_and_recoil.rs`

**Interfaces:**
- Consumes: `WeaponHandlingModifiers` & `AnatomicalHit` / `BodyZone` from `sector0_medical`; `WeaponDef` & `AttachmentDef` from Task 4.
- Produces:
  - `PlayerStance { Standing, Crouching, Prone }` with `hitbox_height_m() -> f32` (`1.80 / 1.50 / 0.60`), `eye_height_m() -> f32` (`1.62 / 1.27 / 0.42`), `base_speed_mult() -> f32` (`1.0 / 0.55 / 0.26`), `recoil_mult()`, `sway_mult()`.
  - `StanceControllerState` with `request_transition(target, from_sprint, ceiling_clearance_m, med_speed_mult) -> StanceTransitionOutcome` (enforces `0.42 s` drop, `0.48 s` rise, `0.55 s` fire lockout on sprint-dive, blocks rise if `ceiling_clearance_m < target.hitbox_height_m()`, computes rear-wall leg pushback vector for `0.95 m` rear body length).
  - `resolve_anatomical_hit_for_stance(foot_pos: [f64; 3], yaw_rad: f32, stance: PlayerStance, hit_pos: [f64; 3], incoming_dir: [f32; 3]) -> AnatomicalHit` (horizontal body mapping in `Prone` per Spec §5.1).
  - `RecoilSolverState` with `on_shot(weapon, attach_v, attach_h, stance, mounted, med: &WeaponHandlingModifiers, rng: f32) -> RecoilImpulse` (first-shot impulse `1.45`/`1.35`, sustained settle `0.78`, `55%` vertical camera recovery over `0.22 s`, 2nd-order spring-damper `ω_n = 28..34`, `ζ = 0.68`) and `step(dt, ads, hold_breath, heat_01, in_rain, in_water)`.
  - `compute_obstruction_01(effective_barrel_len_m: f32, nearest_hit_dist_m: f32) -> f32` (`clamp((L_eff - d) / 0.42, 0, 1)`), `ObstructionPose { Clear, Retracted, HighReady, SideTuck }`, `classify_obstruction(obstruction_01: f32, up_clearance_m: f32) -> ObstructionPose`, `is_muzzle_shot_blocked(eye_to_muzzle_hit_t: Option<f32>) -> bool`.

- [ ] **Step 1: Write failing tests in `crates/sector0_weapons/tests/stance_and_recoil.rs`**

Pin Spec §4.3, §5.1, §5.2 & Review Focus #2 and #3:
- `prone_refuses_stand_under_one_block_ceiling_and_pushes_rear_legs`: `ceiling_clearance_m = 1.05` rejects `Prone -> Crouching` and `Prone -> Standing`; rear wall at `0.30 m` behind player yields forward pushback `>= 0.65 m`.
- `sprint_dive_locks_firing_for_550ms`: `from_sprint == true` transition sets `fire_lockout_s == 0.55` and forward dive impulse `1.6 m/s`.
- `prone_anatomical_hit_routes_front_hits_to_head_arms_thorax_and_rear_to_legs`: front hit at `local_z = +0.55, local_x = 0.0` → `BodyZone::Head`; `local_z = +0.20, local_x = 0.0` → `Thorax`; `local_z = -0.70, local_x = -0.10` → `LeftLeg`.
- `recoil_scales_with_stance_mount_and_medical_broken_arms`: `Prone` (`0.46×`) and `Mounted` (`0.38×`) reduce pitch kick strictly vs `Standing`; broken arm (`med.recoil_mult = 1.45`) amplifies kick `1.45×`; `55%` of vertical camera kick recovers over `0.22 s`.
- `wall_obstruction_grows_with_suppressor_and_blocks_wall_clipping`: at `hit_dist = 0.68 m`, unsuppressed M4 (`0.78 m`) is `Retracted` (can shoot), while suppressed AK-12 (`1.05 m`) has `obstruction_01 > 0.55` → `HighReady` (or `SideTuck` if `up_clearance_m < 0.45`) and blocks firing; `is_muzzle_shot_blocked(Some(0.6)) == true`.

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p sector0_weapons --test stance_and_recoil`
Expected: FAIL (missing modules).

- [ ] **Step 3: Implement `recoil.rs`, `stance.rs`, `obstruction.rs` and export in `lib.rs`**

- [ ] **Step 4: Run full `sector0_weapons` test suite & clippy**

Run: `cargo test -p sector0_weapons; cargo clippy -p sector0_weapons --all-targets -- -D warnings`
Expected: PASS, 0 warnings.

- [ ] **Step 5: Commit**

```powershell
git add crates/sector0_weapons/src/{recoil.rs,stance.rs,obstruction.rs,lib.rs} crates/sector0_weapons/tests/stance_and_recoil.rs
git commit -m "feat(weapons): add 3-layer recoil, prone stance/hitbox, and wall-obstruction physics"
```

---

### Task 7: Lockstep Wire Protocol `sector0:v1` (`0x30..0x39`) in Rust & Java

**Files:**
- Modify: `crates/sector0_protocol/src/{limits.rs,messages.rs,codec.rs}`
- Test: `crates/sector0_protocol/tests/wire_roundtrip.rs`
- Modify: `client/src/main/java/com/sector0/client/protocol/{Sector0Limits.java,Sector0Messages.java,Sector0Codec.java}`
- Test: `client/src/test/java/com/sector0/client/protocol/Sector0CodecTest.java`

**Interfaces:**
- Produces exact big-endian packets from Spec §9.2 with finite-float checks and length caps (`MAX_MAG_ROUNDS = 60`, `MAX_ATTACH_ID_LEN = 48`):
  - `ClientMessage`: `0x30 WeaponFireRequest`, `0x31 WeaponActionRequest`, `0x32 WeaponAttachSwapRequest`, `0x33 MagPackAction`, `0x34 PlayerStanceRequest`, `0x35 WeaponObstructionSync` (`tactical_flags` bit `3` = `infantry_nvg_active`).
  - `ServerMessage`: `0x30 WeaponStateSync`, `0x31 WeaponShotBroadcast`, `0x32 WeaponBulletImpact`, `0x33 WeaponBulletBounce`, `0x34 MagPackSessionSync`, `0x35 PlayerStanceSync`, `0x36 PlayerWeaponVisualSync`, `0x37 WeaponHitFeedback`.

- [ ] **Step 1: Write failing Rust & Java round-trip and malformed-input tests**

Add round-trip tests for all 14 new packets (`0x30..0x35` C2S, `0x30..0x37` S2C), plus reject tests for `mag_rounds.len() > 60`, `NaN` in `muzzle_pos`/`dir`, unknown action tags, and cross-verify exact byte hex vectors between Rust and Java.

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p sector0_protocol; cd client; .\gradlew.bat test --tests "*Sector0CodecTest" --no-daemon`
Expected: FAIL (missing variants/records).

- [ ] **Step 3: Implement Rust & Java lockstep messages, limits, and codecs**

Preserve all existing tags `0x01..0x2C` untouched. Guard all floats with `is_finite()`, enforce explicit length limits.

- [ ] **Step 4: Run Rust & Java protocol tests and clippy**

Run: `cargo test -p sector0_protocol; cargo clippy -p sector0_protocol --all-targets -- -D warnings; cd client; .\gradlew.bat test --tests "*Sector0CodecTest" --no-daemon`
Expected: PASS on both sides, 0 warnings.

- [ ] **Step 5: Commit**

```powershell
git add crates/sector0_protocol client/src/main/java/com/sector0/client/protocol client/src/test/java/com/sector0/client/protocol
git commit -m "feat(protocol): add lockstep firearms and tactical stance messages 0x30..0x37"
```

---

## Phase 3: Rust Server Integration (`crates/sector0_server`)

### Task 8: Server Weapon Items, NBT Serialization, Anti-Dupe Attachment Swap & Mag-Pack Sessions (`weapon_items.rs`, `weapon_plugin.rs`)

**Files:**
- Create: `crates/sector0_server/src/weapon_items.rs`
- Create: `crates/sector0_server/src/weapon_plugin.rs`
- Modify: `crates/sector0_server/src/equipment_items.rs` (register weapon/attachment/mag/box item IDs & proxy items)
- Modify: `crates/sector0_server/src/commands.rs` (add `/s0 give_weapons` giving AK-12, M4A1, all 17 attachments/mags, and 7 ammo box types)
- Modify: `crates/sector0_server/src/lib.rs` (register `WeaponPlugin`)

**Interfaces:**
- Consumes: `sector0_weapons::{WeaponCatalog, WeaponInstanceState, ActiveMagPackSession, MagazineStack, AmmoBoxStack}`; `sector0_protocol` `0x30..0x37`.
- Produces:
  - NBT read/write helpers in `weapon_items.rs` for all keys in Spec §9.3 (`sector0_item_id`, `sector0_nonce`, `sector0_chamber`, `sector0_fire_mode`, `sector0_tac_mode`, `sector0_bolt_open`, `sector0_mag_id`, `sector0_mag_rounds`, `sector0_att_*`, `sector0_shots_total`, `sector0_ammo_id`, `sector0_ammo_count`).
  - `WeaponServerRegistry` Bevy resource loading `assets/weapons/weapons_catalog.json` at startup.
  - Handlers for `0x31 WeaponActionRequest`, `0x32 WeaponAttachSwapRequest` (atomic in-place swap even at full inventory!), `0x33 MagPackAction` (server slot-lock + inventory click/drop interceptor cancelling session before mutation + `>= 320 ms` step commit).

- [ ] **Step 1: Write failing server integration tests for NBT round-trip, full-inventory attach swap, and anti-dupe mag-pack session**

In `crates/sector0_server/src/weapon_items.rs` (`#[cfg(test)]`) and `crates/sector0_server/src/weapon_plugin.rs` (`#[cfg(test)]`):
- `weapon_nbt_roundtrips_lifo_rounds_attachments_and_wear_counter`
- `attach_swap_succeeds_at_full_inventory_by_swapping_into_vacated_slot`
- `mag_pack_session_cancels_on_slot_drop_or_move_preserving_exact_round_count` (Review Focus #1).

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p sector0_server weapon_`
Expected: FAIL.

- [ ] **Step 3: Implement `weapon_items.rs`, session/swap handlers in `weapon_plugin.rs`, `equipment_items.rs` hooks, and `/s0 give_weapons` in `commands.rs`**

Ensure every inventory mutation replaces the `ItemStack` cleanly through `mcrs` inventory APIs with fresh/verified `sector0_nonce`, zero `unwrap()`, and immediate `WeaponStateSync (0x30)` + `PlayerWeaponVisualSync (0x36)` broadcasts.

- [ ] **Step 4: Run server tests and clippy**

Run: `cargo test -p sector0_server; cargo clippy --workspace --all-targets -- -D warnings`
Expected: PASS, 0 warnings.

- [ ] **Step 5: Commit**

```powershell
git add crates/sector0_server/src/{weapon_items.rs,weapon_plugin.rs,equipment_items.rs,commands.rs,lib.rs}
git commit -m "feat(server): add weapon NBT items, atomic attachment swaps, anti-dupe mag packing, and /s0 give_weapons"
```

---

### Task 9: Server Small-Arms Ballistics (DDA Penetration/Ricochets, Medical/Vehicle Routing, Wall-Clip Reject) & Prone Stance (`Z`)

**Files:**
- Modify: `crates/sector0_server/src/weapon_plugin.rs`
- Modify: `crates/sector0_server/src/ballistics_plugin.rs` (share voxel DDA + vehicle armor/deco hit helpers cleanly without duplicating)

**Interfaces:**
- Consumes: `sector0_weapons::{BulletFlightState, resolve_voxel_impact, to_medical_hit_input, StanceControllerState, resolve_anatomical_hit_for_stance, is_muzzle_shot_blocked}`; `sector0_medical::armor_hook::resolve_armored_hit`; `mcrs_minecraft_pose::EntityPose`.
- Produces:
  - `ActiveSmallArmsBullet` ECS entity stepped at 20 Hz with continuous segment DDA (`prev_pos -> new_pos`) sorted against voxels, `VehicleSpec` OBBs/deco cubes, players, and `RagdollNpc`s.
  - `PlayerStanceServerState` component handling `0x34 PlayerStanceRequest` (sets `EntityPose::Swimming` for `Prone`, validates ceiling clearance `1.50/1.80 m`, clamps rear-wall `0.95 m` leg pushback, broadcasts `PlayerStanceSync 0x35`, suppresses vanilla move-setback false positives while prone/crawling).
  - `0x30 WeaponFireRequest` validator (rejects spoofed RPM, empty chamber, or blocked `eye_pos -> muzzle_world` ray; increments `wear.shots_fired_total`, computes 6-ray `enclosure_q`, broadcasts `0x31 WeaponShotBroadcast`, emits `0x32 WeaponBulletImpact` / `0x33 WeaponBulletBounce`).

- [ ] **Step 1: Write failing server unit tests for wall-clip shot rejection, DDA penetration/ricochet, vehicle deco/cab hits, and prone stance ceiling/hitbox**

Pin Review Focus #2 & #3:
- `forged_muzzle_past_concrete_wall_is_rejected_by_server`
- `small_arms_bullet_penetrates_wood_exits_and_ricochets_off_concrete_angle`
- `prone_player_blocked_from_standing_under_1block_ceiling_and_front_shot_hits_head`
- `small_arms_non_pen_on_tank_armor_triggers_ricochet_without_hull_damage`

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -p sector0_server weapon_plugin`
Expected: FAIL.

- [ ] **Step 3: Implement firing validation, DDA bullet simulation, medical/vehicle hit routing, and `Prone` stance synchronization in `weapon_plugin.rs`**

Wire `resolve_armored_hit` for players and 7-zone `RagdollNpc`s using `resolve_anatomical_hit_for_stance`; break glass blocks (`Glass`) on hit; broadcast `0x31/0x32/0x33/0x35/0x36`.

- [ ] **Step 4: Run full Rust verification suite**

Run: `cargo fmt --check; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; cargo build --bin sector0_server`
Expected: All pass cleanly with 0 warnings.

- [ ] **Step 5: Commit**

```powershell
git add crates/sector0_server/src/{weapon_plugin.rs,ballistics_plugin.rs}
git commit -m "feat(server): add small-arms DDA ballistics, ricochets, wall-clip protection, and prone stance sync"
```

---

## Phase 4: Java Client 1P/3P Render, Procedural Physics, Wall-Obstruction, Prone (`Z`) & Diegetic Attachment Swap

### Task 10: Weapon Asset Registry, Modular 1P/3P Bone-Anchored Renderer, Procedural Physics & Hardcore HUD

**Files:**
- Create: `client/src/main/java/com/sector0/client/weapon/{WeaponAssetRegistry.java,WeaponSpecLoader.java,WeaponClientState.java,WeaponProceduralPhysics.java,WeaponWorldRenderer.java}`
- Modify: `client/src/main/java/com/sector0/client/mixin/{HudMixin.java,AvatarRendererMixin.java,CameraMixin.java}`
- Modify: `client/src/main/java/com/sector0/client/Sector0ClientMod.java`
- Test: `client/src/test/java/com/sector0/client/weapon/WeaponProceduralPhysicsTest.java`

**Interfaces:**
- Consumes: `assets/sector0/weapon_models/` (Tasks 1–2), `Sector0Messages` `0x30/0x35/0x36`, `MedicalClientState` (`WeaponHandlingModifiers`).
- Produces:
  - `WeaponAssetRegistry`: caches base rifles, 17 modular attachments/mags, ammo boxes/cartridges (`unitsPerMeter = 32.0f`) + `.animation.json` clips.
  - `WeaponWorldRenderer`: renders 1P weapon + hands + docked child `.geo.json` attachments on `slot_*` matrices + dynamic `muzzle_point` offset; renders 3P weapon, docked attachments, tactical stance (`Prone` horizontal elbow-rest & crawl cycle, `HighReady`/`SideTuck` obstruction) in `AvatarRendererMixin`.
  - `WeaponProceduralPhysics`: 3-layer spring-damper recoil (`CameraKick` + `55%` recovery, `WeaponSpring`, weight lag, Lissajous breath + `LCtrl` hold-breath `5.5 s`), 3-ray `WallObstruction` solver (`L_eff = base + muzzle.delta`), cover-mount detector (`recoil × 0.38`, `sway × 0.32`).
  - `HudMixin`: hides vanilla crosshair whenever holding a rifle (hipfire & ADS; allows compact slot-dot only when `WeaponClientState.isCustomizeMode()`), renders zero persistent numeric ammo HUD.

- [ ] **Step 1: Write failing JUnit 5 tests in `WeaponProceduralPhysicsTest.java`**

Pin:
- `wallObstructionTransitionsClearToRetractedToHighReadyAndSideTuckUnderLowCeiling` (verifying suppressor `+0.19 m` triggers High-Ready earlier than bare muzzle).
- `cameraKickRecovers55PercentAndScalesWithProneAndBrokenArm`
- `coverMountEngagesOverWaistHighBlockWithClearSightline`

- [ ] **Step 2: Run test to verify failure**

Run: `cd client; .\gradlew.bat test --tests "*WeaponProceduralPhysicsTest" --no-daemon`
Expected: FAIL.

- [ ] **Step 3: Implement `WeaponAssetRegistry`, `WeaponSpecLoader`, `WeaponClientState`, `WeaponProceduralPhysics`, `WeaponWorldRenderer`, and `HudMixin`/`AvatarRendererMixin`/`CameraMixin` hooks**

Wire smooth eye-height transition in `CameraMixin` (`1.62 ↔ 1.27 ↔ 0.42 m` over `0.42/0.48 s`, prone pitch clamp `-30°..+55°`, dive camera nod) and 3P horizontal prone + crawl bone poses in `AvatarRendererMixin` (overriding vanilla swim animation when `PlayerStance == Prone`).

- [ ] **Step 4: Run client tests**

Run: `cd client; .\gradlew.bat test --tests "*Weapon*" --no-daemon`
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add client/src/main/java/com/sector0/client/weapon client/src/main/java/com/sector0/client/mixin client/src/main/java/com/sector0/client/Sector0ClientMod.java client/src/test/java/com/sector0/client/weapon
git commit -m "feat(client): add modular 1P/3P weapon renderer, procedural recoil/wall-obstruction, prone camera, and hardcore HUD"
```

---

### Task 11: Conflict-Free Keybinds (`Z`, `R`, `B`, `U`, `K`, `J`, `H`/`F`, `LCtrl`) & Diegetic In-Hand Attachment Swapping (`WeaponCalloutRenderer`)

**Files:**
- Create: `client/src/main/java/com/sector0/client/weapon/WeaponCalloutRenderer.java`
- Modify: `client/src/main/java/com/sector0/client/input/Sector0Keybinds.java`
- Modify: `client/src/main/java/com/sector0/client/mixin/KeyboardInputMixin.java`
- Modify: `client/src/main/java/com/sector0/client/weapon/WeaponWorldRenderer.java` (white `1.5 px` inverted-hull outline pass on targeted 3D attachment mesh!)
- Test: `client/src/test/java/com/sector0/client/weapon/WeaponCustomizeSlotResolverTest.java`

**Interfaces:**
- Consumes: `WeaponClientState`, `WeaponWorldRenderer`, `Sector0Network`, `MedicalCalloutRenderer` visual styling.
- Produces:
  - Conflict-free on-foot bindings from Spec §9.1: `Z` prone, `R` reload, `B` fire mode, `U`/`Shift+U` tactical toggle/cycle (`T` untouched for vanilla chat!), `K` infantry NVG, `J` mag check, `H` customize mode, `F`/`Shift+F` cycle attachment (draining vanilla `keySwapOffhand` while in customize mode), `LCtrl` ADS hold breath (`LShift` strictly crouch/prone-to-crouch!).
  - Diegetic `InspectCustomize` mode matching both reference videos: weapon rotates sideways in live world (`0.45×` walk speed, instant cancel on `LMB`/`RMB`/`Sprint`/`H`/`ESC`), crosshair/scroll selects one of 5 slots (`slot_optic..slot_mag`), selected 3D attachment mesh renders crisp `#FFFFFF` outline, floating `WeaponCalloutRenderer` card anchored above the bone shows slot name, `k/N` counter, compatible mini-icons from **real player inventory** + `[∅ Снять]`, and `[F] Сменить` / `[Shift+F] Назад`.
  - Brief diegetic callout toasts (`2.0–2.5 s`) for `mag_check` (`J`) verbal estimate and fire-mode switch (`B`).

- [ ] **Step 1: Write failing tests in `WeaponCustomizeSlotResolverTest.java`**

Pin:
- `onlyInventoryOwnedCompatibleAttachmentsAppearPlusEmptySlot`
- `keybindMatrixHasZeroConflictWithVehicleRadioMedicalAndVanillaChat` (verifies `U` ≠ `T`, `LCtrl` ≠ `LShift`, `J` ≠ `LAlt`, `H`/`Z`/`K` gated to `!seatedBefore`).
- `obstructionAbove55PercentBlocksWeaponFireRequestAndCancelsAds` (Review Focus #2).

- [ ] **Step 2: Run tests to verify failure**

Run: `cd client; .\gradlew.bat test --tests "*WeaponCustomizeSlotResolverTest" --no-daemon`
Expected: FAIL.

- [ ] **Step 3: Implement `WeaponCalloutRenderer`, white 3D outline pass in `WeaponWorldRenderer`, and on-foot input routing in `Sector0Keybinds.java` + `KeyboardInputMixin.java`**

- [ ] **Step 4: Run client tests & build jar**

Run: `cd client; .\gradlew.bat test jar --no-daemon`
Expected: PASS, `BUILD SUCCESSFUL`.

- [ ] **Step 5: Commit**

```powershell
git add client/src/main/java/com/sector0/client/weapon client/src/main/java/com/sector0/client/input/Sector0Keybinds.java client/src/main/java/com/sector0/client/mixin/KeyboardInputMixin.java client/src/test/java/com/sector0/client/weapon
git commit -m "feat(client): add diegetic white-outline attachment customization and conflict-free infantry keybinds"
```

---

## Phase 5: Tactile 3D Magazine-Packing Minigame (`MagPackingScreen`)

### Task 12: 3D PiP Magazine-Packing Minigame (`MagPackingPipRenderer` & `MagPackingScreen`)

**Files:**
- Create: `client/src/main/java/com/sector0/client/weapon/ui/{MagPackingPipRenderer.java,MagPackingScreen.java}`
- Modify: `client/src/main/java/com/sector0/client/input/Sector0Keybinds.java` (open `MagPackingScreen` on `RMB` holding a magazine or ammo box, sending `MagPackAction(OpenSession)`)
- Modify: `client/src/main/java/com/sector0/client/mixin/KeyboardInputMixin.java` (allow `0.25×` slow crouch creep while open; cancel cleanly on `Sprint`/`Jump`/`ESC`/damage `>= 5 HP`)
- Test: `client/src/test/java/com/sector0/client/weapon/MagPackingInteractionTest.java`

**Interfaces:**
- Consumes: `WeaponAssetRegistry` (magazines, ammo boxes, 3D cartridges), `MedicalInspectionPipRenderer` RenderPearl PiP pattern, `MagPackAction (0x33)` / `MagPackSessionSync (0x34)`.
- Produces:
  - Non-pausing (`isPauseScreen() == false`) 3D tactile screen showing the real inventory ammo box (left) and magazine top feed-lips/window (center) + mixed LIFO stack & box switcher (right).
  - Step-by-step physical interaction (Spec §6.2):
    1. `LMB` on `box_lid` swings lid open (`-115°`, `0.45 s`, `weapon.ammo_box_open`), revealing exact `box_count` 3D cartridges inside.
    2. `LMB` on cartridge picks it up to cursor (colored tip by `ammo_id`).
    3. Moving over feed-lips notch + `LMB`/down-back motion depresses 3D `follower` spring (`-0.35 u`), smoothly drops & seats round under `feed_lips` (`0.28 s`, pitch-escalating `weapon.mag_load_click`), steps visible mag-window column down, and sends `MagPackAction(LoadOne)`.
    4. Holding `LMB` on open box after first round runs animated `0.48 s/round` continuous feed (each round individually animated & server-committed); `RMB` on top round sends `UnloadOne`.

- [ ] **Step 1: Write failing tests in `MagPackingInteractionTest.java`**

Pin:
- `lidMustBeOpenedBeforePickingCartridge`
- `holdContinuousFeedRespectsMinimum320msServerIntervalAndStopsAtMagCapacityOrEmptyBox`
- `unloadAndSwitchBoxProduceCorrectMagPackActionPayloads`

- [ ] **Step 2: Run tests to verify failure**

Run: `cd client; .\gradlew.bat test --tests "*MagPackingInteractionTest" --no-daemon`
Expected: FAIL.

- [ ] **Step 3: Implement `MagPackingPipRenderer.java`, `MagPackingScreen.java`, and input hooks**

- [ ] **Step 4: Run client tests**

Run: `cd client; .\gradlew.bat test --tests "*MagPacking*" --no-daemon`
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add client/src/main/java/com/sector0/client/weapon/ui client/src/main/java/com/sector0/client/input/Sector0Keybinds.java client/src/main/java/com/sector0/client/mixin/KeyboardInputMixin.java client/src/test/java/com/sector0/client/weapon
git commit -m "feat(client): add tactile 3D PiP magazine-packing minigame with lid, follower spring, and mixed loads"
```

---

## Phase 6: Visual FX, Optics, Laser, Blinding Flashlight, Infantry NVG, Physical Acoustics & Live GPU QA

### Task 13: Shot VFX, Tracers, 3D Casings, Parallax-Free Optics, Laser, Blinding Flashlight & `weapon_fx.json` Shader

**Files:**
- Create: `client/src/main/resources/assets/sector0/shaders/post/s0_weapon_fx.fsh`
- Create: `client/src/main/resources/assets/sector0/post_effect/weapon_fx.json`
- Create: `client/src/main/java/com/sector0/client/weapon/{WeaponShaderBridge.java,FlashlightGlareSolver.java,WeaponOpticReticleRenderer.java}`
- Modify: `client/src/main/java/com/sector0/client/vfx/{MuzzleBlastPool.java,ShellCasingPool.java,Sector0VfxRenderer.java,DecalTextureAtlas.java}`
- Modify: `client/src/main/java/com/sector0/client/render/{Sector0ShaderBridge.java,HeadlightProjector.java}` (push flashlight spotlights & muzzle point lights; raster fallback at `ShaderTier.OFF`)
- Modify: `client/src/main/java/com/sector0/client/mixin/{GameRendererMixin.java,PostPassMixin.java}` (bind `WeaponFxData` `96`-byte UBO; chain `nvg.json → weapon_fx.json` on foot; run unconditionally at `ShaderTier.OFF` when active `> 0.002`; 2D HUD glare fallback under Iris!)
- Test: `client/src/test/java/com/sector0/client/weapon/FlashlightGlareSolverTest.java`

**Interfaces:**
- Consumes: `WeaponShotBroadcast (0x31)`, `WeaponBulletImpact (0x32)`, `WeaponBulletBounce (0x33)`, `PlayerWeaponVisualSync (0x36)`, `OpticsState` (extended with dismounted infantry NVG toggle `K` + `can_use_infantry_nvg` hook).
- Produces:
  - Per-muzzle 3D flash (AK-12 side gas fins, M4 3-prong star, `-85%` suppressor flash + ejection-port gas wisp), dynamic muzzle light (`7.5 m` / `1.8 m`), barrel/suppressor overheat wisps + thermal cherry tint + bright FLIR glow, `casing_545_steel` / `casing_556_brass` in `ShellCasingPool` with rifle-specific ejection vectors.
  - Bullet visuals: subtle air-glint for ball/AP rounds, `12 m` delayed ignition glowing tracers (`#42FF68` / `#FF4828`) with dynamic night light & visible kinked ricochet arc, per-material impact sparks/chips/dust/exit-burst/bullet-hole decals.
  - Parallax-free reticle projection for `1P87` & `EOTech EXPS3` (auto-dimmed in NVG); `2.8×`/`4.0×` zoom + BDC reticle + recoil eye-relief vignette for `1P78`/`ACOG` (+ backup 1× toggle on `ACOG`); visible + NVG-only IR laser rays/dots.
  - `FlashlightGlareSolver.evaluate(...)` implementing exact Spec §7.4 formula ($f_{\text{beam}} \cdot f_{\text{view}} \cdot f_{\text{dist}} \cdot f_{\text{dark}} \cdot \text{nvg\_boost}$, `0.06 s` attack / `0.48 s` pupil recovery) + world starburst over enemy lens + `s0_weapon_fx.fsh` veiling glare, suppression edge-blur, heat shimmer, and NVG depth-reconstructed IR/flashlight spot lighting.

- [ ] **Step 1: Write failing tests in `FlashlightGlareSolverTest.java`**

Pin Spec §7.4 & Review Focus #5:
- `flashlightBlindsStronglyInDarknessAndMildlyInBrightDaylight`: same `8 m` head-on beam gives `glare > 0.85` at `ambient = 0.05` vs `glare <= 0.16` at `ambient = 1.0`.
- `nvgAmplifiesFlashlightAndIrFloodBy2_5xAndWallOccludesToZero`: `nvgActive = true` hits `1.0` saturation at `15 m` (including `tac_peq15` IR flood, which gives `0.0` with `nvgActive = false`); blocked LOS returns `0.0`.
- `weaponFxActiveEvenAtShaderTierOffAndIrisUsesHudGlareFallback` (verifies anti-cheat invariant!).

- [ ] **Step 2: Run tests to verify failure**

Run: `cd client; .\gradlew.bat test --tests "*FlashlightGlareSolverTest" --no-daemon`
Expected: FAIL.

- [ ] **Step 3: Implement `s0_weapon_fx.fsh`, `weapon_fx.json`, `WeaponShaderBridge`, `FlashlightGlareSolver`, `WeaponOpticReticleRenderer`, and VFX/mixin integrations**

- [ ] **Step 4: Run client tests & shader/jar build**

Run: `cd client; .\gradlew.bat test jar --no-daemon`
Expected: PASS, `BUILD SUCCESSFUL`.

- [ ] **Step 5: Commit**

```powershell
git add client/src/main/resources/assets/sector0/{shaders/post/s0_weapon_fx.fsh,post_effect/weapon_fx.json} client/src/main/java/com/sector0/client/{weapon,vfx,render,mixin} client/src/test/java/com/sector0/client/weapon
git commit -m "feat(client): add shot VFX, tracers, parallax optics, laser, Tarkov blinding flashlight, and infantry NVG"
```

---

### Task 14: Physical Small-Arms Acoustics (`343 m/s` Delay, Supersonic Crack vs Subsonic Whiz, Suppression, Indoor Reverb & Wall Occlusion)

**Files:**
- Create: `client/src/main/java/com/sector0/client/audio/DelayedAcousticQueue.java`
- Modify: `client/src/main/java/com/sector0/client/vfx/SupersonicCrackSolver.java` (lower `MIN_CALIBER_MM` to `4.5f`, split supersonic N-wave crack `<= 12 m` vs subsonic Doppler whiz `<= 6 m`, add near-miss suppression pulse `<= 3.5 m` & ear-flinch `< 1.1 m` feeding `WeaponShaderBridge` + `CameraShakeController`)
- Modify: `client/src/main/java/com/sector0/client/audio/Sector0AudioEngine.java` (register all `weapon.*` & `player.*` `SoundEvent`s; route `WeaponShotBroadcast` through `DelayedAcousticQueue` with `Δt = dist / 343.0` for `dist >= 8 m`, 3-tier `Near/Mid/Far` crossfade, indoor vs outdoor tail from `enclosure_q`, 3-ray wall occlusion/diffraction probe, and mild indoor full-auto ear ringing via `ConcussionController.addAcousticMild`)
- Test: `client/src/test/java/com/sector0/client/audio/SmallArmsAcousticsTest.java`

**Interfaces:**
- Consumes: `WeaponShotBroadcast (0x31)`, `WeaponBulletBounce (0x33)`, `WeaponShaderBridge.addSuppressionPulse(float)`, `ConcussionController.addAcousticMild(float)`.
- Produces:
  - `DelayedAcousticQueue`: priority/tick queue scheduling distant muzzle reports by exact physical arrival time (`d / 343.0 s`).
  - `SupersonicCrackSolver.FlybyOutcome { SupersonicCrack, SubsonicWhiz }` with exact Mach-cone tangent emit point `backDist = d / sqrt(M² - 1)` and Doppler pitch ratio `c / (c ± v_r)`.

- [ ] **Step 1: Write failing tests in `SmallArmsAcousticsTest.java`**

Pin Spec §7.5 & Review Focus #4:
- `supersonic545CrackArrivesBeforeDelayedMuzzleReportAt170m`: verifies crack emits at `t ≈ 0.21 s` perpendicular to flight line while queued muzzle report fires at `t = 170 / 343 ≈ 0.496 s`.
- `subsonic545UsProducesZeroCrackAndOnlyDopplerWhizWithin6m`: `303 m/s` bullet at `1.0 m` returns `SubsonicWhiz` (never `SupersonicCrack`) and zero flinch spike.
- `wallOcclusionAttenuatesBlockedPathsAndDiffractsAroundOpenDoorway`: all 3 rays blocked by 2 concrete blocks applies `0.55^2` gain + muffled layer; 1 clear side ray applies `0.72` diffraction gain.
- `closeNearMissWithin3_5mTriggersSuppressionAndMicroFlinchReducedWhenProne`: `1.2 m` pass emits suppression pulse and flinch scaled `0.55×` in `Prone`.

- [ ] **Step 2: Run tests to verify failure**

Run: `cd client; .\gradlew.bat test --tests "*SmallArmsAcousticsTest" --no-daemon`
Expected: FAIL.

- [ ] **Step 3: Implement `DelayedAcousticQueue.java`, update `SupersonicCrackSolver.java` and `Sector0AudioEngine.java`**

- [ ] **Step 4: Run client tests & build**

Run: `cd client; .\gradlew.bat test jar --rerun-tasks --no-daemon`
Expected: PASS, `BUILD SUCCESSFUL`.

- [ ] **Step 5: Commit**

```powershell
git add client/src/main/java/com/sector0/client/audio client/src/main/java/com/sector0/client/vfx/SupersonicCrackSolver.java client/src/test/java/com/sector0/client/audio
git commit -m "feat(audio): add physical 343 m/s gunfire delay, small-arms crack/whiz, suppression, reverb, and wall occlusion"
```

---

### Task 15: End-to-End Verification & Live GPU QA (`sector0-qa` MCP)

**Files:**
- No new production files; verifies entire feature branch end-to-end.

- [ ] **Step 1: Run complete automated Rust & Java checks**

Run:
```powershell
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --bin sector0_server
cd client; .\gradlew.bat test jar --rerun-tasks --no-daemon
```
Expected: All exit `0` with zero warnings and 100% passing tests.

- [ ] **Step 2: Run live GPU QA via `sector0-qa` MCP and visually inspect every screenshot via `read_file`**

Start server + spawn two clients (or client + test NPC via `qa_start_server` / `qa_spawn_client` / `qa_connect`, retrying once on transient packet-125):
1. Run `/s0 give_weapons` and screenshot `ak12_2023` and `m4a1_block2` in 1P and 3P — verify detailed geometry, zero vanilla crosshair, zero numeric ammo HUD, clean `32 u/m` 1:1 scale.
2. Press `H` (diegetic customize) → screenshot bright white 3D outline + floating callout card (`[F] Сменить` / `[Shift+F] Назад`), swap `optic_acog_ta31`, `muzzle_ak12_suppressor`, `grip_rk1_vert`, `tac_klesh2ps`.
3. Walk flush against a concrete wall with suppressed AK-12 → screenshot High-Ready wall retraction (zero wall clipping!) and verify firing is blocked.
4. Press `Z` → screenshot prone pose (`0.6` block eye height) crawling under a 1-block arch, verify stand-up blocked under ceiling and 3P horizontal prone pose.
5. Open `MagPackingScreen` (`RMB` with mag + ammo box) → screenshot open lid, cartridge transfer, follower depression, mixed load, and verify zero round duplication after closing/dropping.
6. Set night time (`/time set midnight`), shine `tac_klesh2ps` at second client (both naked-eye and with infantry NVG `K`, plus `ShaderTier.OFF`) → screenshot Tarkov blinding starburst + screen glare washout and `PEQ-15` IR beam visibility only in NVG!
7. Fire `5.45 БС` + `5.45 Т` at grazing angle against concrete/tank armor and through wooden planks → verify glowing ricochet arc, sparks, bullet-hole decals, and ejected 3D casings.
8. Stop all QA clients and server (`qa_stop_client`, `qa_stop_server`).

- [ ] **Step 3: Final git status audit**

Run: `git status --short`
Expected: Clean branch with only intended firearms files committed; ready for PR/merge after user sign-off.
