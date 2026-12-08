# Block 1: Weapon Models, Canonical Rig & Non-Fullscreen 3D Optics Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use `superpowers:subagent-driven-development` (recommended) or `superpowers:executing-plans` to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Rebuild `ak12_2023`, `m4a1_block2`, all 4 optics, and key modular attachments in Blockbench onto the canonical CoD/TACZ-grade bone skeleton (`450–650` cubes/rifle, hollow octagonal scope tubes), and replace the fullscreen black 2D scope overlay with a genuine non-fullscreen 3D ocular scope renderer (Approach A) with parallax-free clipped reticles, dynamic eye-relief scope shadow, and depth-guarded peripheral DoF.

**Architecture:** Extend `weapons_catalog.json` + Rust/Java `AttachmentDef` with per-optic `ocular_lens_radius_u` and `ads_eye_relief_z_m` metadata; rebuild the 3D `.bbmodel`/`.geo.json`/`.png` assets onto a unified bone tree (`camera`, `right_arm_root`/`right_forearm`, `left_arm_root`/`left_forearm`, `slot_mag_extra`, `ocular_rim`/`lens_rear`/`reticle_plane`/`eye_anchor`); eliminate `hideForMagnifiedScope` in `WeaponWorldRenderer` and fullscreen 2D reticle/blackout in `WeaponOpticReticleRenderer` + `s0_weapon_fx.fsh`, rendering circularly clipped 3D reticles and dynamic eye-relief shadow directly inside the hollow 3D scope tube while keeping the weapon and peripheral world visible at 0% FPS cost.

**Tech Stack:** Rust (`nightly-2026-09-02`, `sector0_weapons`, `serde`), Java 25 (Fabric MC `26.4-snapshot-7`, RenderPearl, JOML, JUnit 5), GLSL 330 (`s0_weapon_fx.fsh`), Blockbench MCP (`blockbench-mcp-modeling` / `modeling-military-blockbench`), `sector0-qa` MCP.

**Spec:** [docs/superpowers/specs/2026-12-09-weapons-animations-immersion-overhaul-design.md](../specs/2026-12-09-weapons-animations-immersion-overhaul-design.md) (§1–§3, §8.2 Block 1). *(Blocks 2–5 are planned in dedicated sequential plans after Block 1 lands so every signature and bone anchor reflects live code.)*

## Global Constraints
- **Pure Rust crates:** `crates/sector0_weapons` MUST NOT depend on `bevy`, `tokio`, or `mcrs_*`; no `unwrap()`/`expect()`/`panic!()` outside `#[cfg(test)]`; all floats guarded with `is_finite()`.
- **Coordinates & Scale:** World `16 u = 1 m`; firearms & attachments `32 u = 1 m` (`units_per_meter = 32.0`), forward `-Z`, right `+X`, up `+Y`.
- **Visual aesthetic:** Strict voxel/pixel-art Minecraft style (`NEAREST` texture filtering, no photorealistic meshes or photo textures).
- **Direct TACZ code/asset porting forbidden:** TACZ is a quality benchmark only; all geometry, textures, and code are authored natively for Sector-0.
- **Shader UBO & Anti-Cheat Invariants:** `Sector0ShaderData` (`912 B`) and `MedicalFxData` MUST NOT be modified; `WeaponFxData` remains `12 × vec4 = 192 B` `std140`, runs even at `ShaderTier.OFF` when glare/suppression/heat/spot is active, and yields cleanly to FLIR/NVG and Iris (preserving Iris 2D HUD glare/suppression fallback).
- **Creative Inventory Contract:** All existing weapon/attachment/mag/ammo IDs, NBT keys, icons, and translations remain 100% intact and pass `CreativeInventoryParityTest`.
- **Git discipline:** Work on a dedicated feature branch (e.g. `feat/weapons-overhaul-block1`); never `git add -A` (stage only task files, leaving unrelated WIP crew sounds untouched).

## Review Focus
- **Hollow scope bore occlusion:** An exported cube in `optic_1p78_kashtan` or `optic_acog_ta31` accidentally protruding inside `ocular_lens_radius_u` along `-Z` would block the player's view in ADS → pinned by Task 3's bore-clearance test (`magnifiedOpticsHaveUnobstructedCircularBore`).
- **Eye-relief shadow blackout / `NaN` under extreme recoil or FOV:** Large recoil/lag or non-finite inputs could zero out the lens opening permanently or emit `NaN` vertices → pinned by Task 4's eye-relief clamp & finite-guard test (`eyeReliefShadowClampsGracefullyAndGuardsNonFinite`).
- **Peripheral DoF blurring the 3D scope housing itself:** Without foreground depth guarding in `s0_weapon_fx.fsh`, peripheral DoF outside the lens circle would blur the 3D scope tube/rifle → pinned by Task 5's depth-guard uniform/shader contract test (`weaponFxShaderRemovesFullscreenBlackoutAndGuardsForegroundDof`) and Task 6 GPU screenshot check.
- **ACOG backup 1× irons misaligned or stuck magnified:** Toggling `backupIronsActive = true` on `optic_acog_ta31` must suppress the magnified 3D ocular reticle/shadow/DoF, align camera to `backup_eye_anchor`, and restore `0.88×` FOV → pinned by Task 4's `acogBackupIronsDisablesMagnifiedOcularAndUsesBackupAnchor`.
- **Missing optic bones or bare iron sights:** Empty optic slot or an attachment missing `eye_anchor`/`lens_rear` must never throw or divide by zero, falling back cleanly to `ads_iron_eye_offset_u` → pinned by Task 4's `adsEyeResolverFallsBackCleanlyWithoutOpticOrMissingBones`.

---

## File Structure

| File | Responsibility |
|---|---|
| `assets/weapons/weapons_catalog.json` | Add `ocular_lens_radius_u` & `ads_eye_relief_z_m` to all 4 optics; adjust `ads_fov_mult` (`1P78: 0.42`, `ACOG: 0.30`) for non-fullscreen 3D ocular zoom |
| `crates/sector0_weapons/src/spec.rs` | Parse & validate optional `ocular_lens_radius_u` (`>= 0`, finite) and `ads_eye_relief_z_m` (`> 0`, finite) on `AttachmentDef` |
| `assets/weapons/ak12_2023/*` & `assets/weapons/m4a1_block2/*` | High-detail voxel Blockbench models (`450–650` cubes), canonical CoD/TACZ bone hierarchy, pixel-art textures, updated `.sector0.json` anchors |
| `assets/weapons/attachments/optic_*/*` | High-detail (`80–160` cubes) hollow 3D optics with open octagonal scope bores (`1P78`, `ACOG`) and canonical bones (`mount`, `scope_body`, `ocular_rim`, `lens_rear`, `reticle_plane`, `eye_anchor`, `backup_eye_anchor`) |
| `assets/weapons/attachments/{mag_*,muzzle_*,grip_*,tac_*}/*` | Upgraded voxel geometry matching the new rifle proportions while preserving canonical anchor bones (`hand_left_ik`, `muzzle_tip`, `follower`, `spring_marker`, `round_top_1/2`) |
| `client/src/main/java/com/sector0/client/weapon/WeaponSpecLoader.java` | Parse `ocular_lens_radius_u` & `ads_eye_relief_z_m` into `AttachmentDef` with safe defaults |
| `client/src/main/java/com/sector0/client/weapon/WeaponOpticReticleRenderer.java` | Remove 2D fullscreen magnified reticle overlay; add 16-segment circularly clipped 3D magnified reticle + dynamic eye-relief shadow annulus rendered inside `lens_rear` / `reticle_plane`; keep Iris 2D HUD glare/suppression fallback |
| `client/src/main/java/com/sector0/client/weapon/WeaponWorldRenderer.java` | Remove `hideForMagnifiedScope`; compute ADS eye alignment dynamically from optic `eye_anchor`/`backup_eye_anchor` + `ads_eye_relief_z_m`; submit 3D magnified ocular scope & project `lens_rear` screen-space `(u, v, radiusY)` into `WeaponClientState` |
| `client/src/main/java/com/sector0/client/weapon/WeaponClientState.java` | Store projected 3D ocular lens screen circle `(lensScreenU, lensScreenV, lensScreenRadiusY, lensVisible)` for shader bridge |
| `client/src/main/java/com/sector0/client/weapon/WeaponShaderBridge.java` | Replace fullscreen `scopeVignette01` semantics with projected 3D ocular `lensScreenU/V/RadiusY` + peripheral DoF strength & lens-edge chromatic aberration inside the existing `192 B` `WeaponFxData` UBO |
| `client/src/main/java/com/sector0/client/render/Sector0WorldRenderer.java` | Pass projected 3D lens circle + tier-gated peripheral DoF into `WeaponShaderBridge.updateFrameState` |
| `client/src/main/resources/assets/sector0/shaders/post/s0_weapon_fx.fsh` | Remove `outerTube` black fullscreen mask; apply subtle chromatic rim strictly inside projected 3D lens circle and gentle depth-guarded peripheral DoF (`blurMix <= 0.45`) outside it |
| `client/src/test/java/com/sector0/client/weapon/WeaponOpticAndRigTest.java` | New JUnit suite pinning catalog metadata, canonical rifle skeleton bones & cube budgets, hollow scope bore clearance, 3D ocular eye-relief math, backup irons, and fallback safety |
| `client/src/test/java/com/sector0/client/weapon/WeaponCustomizeSlotResolverTest.java` | Update legacy `isMagnifiedScopeOverlayActive` assertions to verify 3D ocular scope activation (never hiding 3D weapon) |
| `client/src/test/java/com/sector0/client/weapon/FlashlightGlareSolverTest.java` | Add assertions for updated `WeaponShaderBridge` 3D ocular UBO packing & `s0_weapon_fx.fsh` non-blackout + foreground depth guard |

---

### Task 1: Optic Lens Metadata & Non-Fullscreen Zoom Calibration (Rust + Java + Catalog)

**Files:**
- Modify: `assets/weapons/weapons_catalog.json:226-325`
- Modify: `crates/sector0_weapons/src/spec.rs:265-300, 591-639`
- Modify: `client/src/main/java/com/sector0/client/weapon/WeaponSpecLoader.java` (`AttachmentDef` record & parser)
- Test: `crates/sector0_weapons/tests/stance_and_recoil.rs`
- Create: `client/src/test/java/com/sector0/client/weapon/WeaponOpticAndRigTest.java`

**Interfaces:**
- Consumes: `assets/weapons/weapons_catalog.json`, `sector0_weapons::WeaponCatalog::load_from_json`, `WeaponSpecLoader.loadDefaultCatalog()`.
- Produces:
  - Rust `AttachmentDef`: `pub ocular_lens_radius_u: f32` (`#[serde(default)]`), `pub ads_eye_relief_z_m: f32` (`#[serde(default = "default_ads_eye_relief_z_m")]` = `0.22`).
  - Java `WeaponSpecLoader.AttachmentDef`: `float ocularLensRadiusU()`, `float adsEyeReliefZM()`.
  - Catalog values: `optic_1p78_kashtan` (`ads_fov_mult = 0.42`, `ocular_lens_radius_u = 0.72`, `ads_eye_relief_z_m = 0.145`), `optic_acog_ta31` (`ads_fov_mult = 0.30`, `ocular_lens_radius_u = 0.68`, `ads_eye_relief_z_m = 0.140`), `optic_1p87` (`ads_fov_mult = 0.85`, `ocular_lens_radius_u = 0.52`, `ads_eye_relief_z_m = 0.215`), `optic_eotech_exps3` (`ads_fov_mult = 0.85`, `ocular_lens_radius_u = 0.58`, `ads_eye_relief_z_m = 0.215`).

- [ ] **Step 1: Write failing Rust test for optic lens metadata and validation**

Add to `crates/sector0_weapons/tests/stance_and_recoil.rs`:
```rust
#[test]
fn catalog_optics_expose_non_fullscreen_zoom_and_ocular_metadata() {
    let raw = include_str!("../../../assets/weapons/weapons_catalog.json");
    let cat = sector0_weapons::WeaponCatalog::load_from_json(raw).expect("valid catalog");
    let kashtan = cat.attachment("optic_1p78_kashtan").expect("1p78");
    assert!((kashtan.ads_fov_mult - 0.42).abs() < 1e-4);
    assert!((kashtan.ocular_lens_radius_u - 0.72).abs() < 1e-4);
    assert!((kashtan.ads_eye_relief_z_m - 0.145).abs() < 1e-4);

    let acog = cat.attachment("optic_acog_ta31").expect("acog");
    assert!((acog.ads_fov_mult - 0.30).abs() < 1e-4);
    assert!((acog.ocular_lens_radius_u - 0.68).abs() < 1e-4);
    assert!((acog.ads_eye_relief_z_m - 0.140).abs() < 1e-4);
}

#[test]
fn negative_ocular_lens_radius_fails_validation() {
    let raw = include_str!("../../../assets/weapons/weapons_catalog.json")
        .replace("\"ocular_lens_radius_u\": 0.72", "\"ocular_lens_radius_u\": -0.5");
    assert!(sector0_weapons::WeaponCatalog::load_from_json(&raw).is_err());
}
```

- [ ] **Step 2: Run Rust test to verify it fails**

Run: `cargo test -p sector0_weapons catalog_optics_expose_non_fullscreen_zoom_and_ocular_metadata`
Expected: FAIL (compile error: no field `ocular_lens_radius_u` / `ads_eye_relief_z_m` on `AttachmentDef`).

- [ ] **Step 3: Implement Rust `AttachmentDef` fields + validation and update `weapons_catalog.json`**

In `crates/sector0_weapons/src/spec.rs`:
- Add `fn default_ads_eye_relief_z_m() -> f32 { 0.22 }`.
- Add `#[serde(default)] pub ocular_lens_radius_u: f32` and `#[serde(default = "default_ads_eye_relief_z_m")] pub ads_eye_relief_z_m: f32` to `AttachmentDef`.
- In `validate_attachment(att)`: call `require_non_neg_finite(att.ocular_lens_radius_u, "attachment.ocular_lens_radius_u")?` and `require_range_finite(att.ads_eye_relief_z_m, 0.05, 0.60, "attachment.ads_eye_relief_z_m")?`.
In `assets/weapons/weapons_catalog.json`:
- Update all 4 optics with the exact values from Interfaces above (leaving all ammo ballistics untouched!).

- [ ] **Step 4: Run Rust tests to verify pass**

Run: `cargo test -p sector0_weapons`
Expected: PASS (all tests including existing ballistics/stance/recoil tests).

- [ ] **Step 5: Write failing Java test in `WeaponOpticAndRigTest.java`**

Create `client/src/test/java/com/sector0/client/weapon/WeaponOpticAndRigTest.java` with:
```java
@Test
void javaCatalogMatchesRustOpticOcularMetadataAndNonFullscreenZoom() {
    WeaponCatalog cat = WeaponSpecLoader.loadDefaultCatalog();
    AttachmentDef kashtan = cat.attachment("optic_1p78_kashtan").orElseThrow();
    assertEquals(0.42f, cat.adsFovMult("optic_1p78_kashtan", false), 1e-4f);
    assertEquals(0.72f, kashtan.ocularLensRadiusU(), 1e-4f);
    assertEquals(0.145f, kashtan.adsEyeReliefZM(), 1e-4f);

    AttachmentDef acog = cat.attachment("optic_acog_ta31").orElseThrow();
    assertEquals(0.30f, cat.adsFovMult("optic_acog_ta31", false), 1e-4f);
    assertEquals(0.88f, cat.adsFovMult("optic_acog_ta31", true), 1e-4f);
    assertEquals(0.68f, acog.ocularLensRadiusU(), 1e-4f);
    assertEquals(0.140f, acog.adsEyeReliefZM(), 1e-4f);
}
```

- [ ] **Step 6: Run Java test to verify it fails, then implement `WeaponSpecLoader.AttachmentDef` parsing**

Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.weapon.WeaponOpticAndRigTest" --no-daemon`
Expected: FAIL (missing `ocularLensRadiusU()` / `adsEyeReliefZM()`).
Then update `WeaponSpecLoader.AttachmentDef` record (keeping backward-compatible canonical/secondary constructor if any test constructs `AttachmentDef` directly) and `parseAttachment` to read `ocular_lens_radius_u` (default `0.0f`, clamped `>= 0`) and `ads_eye_relief_z_m` (default `0.22f`, clamped `[0.05f, 0.60f]`).

- [ ] **Step 7: Re-run Java tests and commit**

Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.weapon.*" --no-daemon`
Expected: PASS.
Commit: `git add assets/weapons/weapons_catalog.json crates/sector0_weapons/src/spec.rs crates/sector0_weapons/tests/stance_and_recoil.rs client/src/main/java/com/sector0/client/weapon/WeaponSpecLoader.java client/src/test/java/com/sector0/client/weapon/WeaponOpticAndRigTest.java; git commit -m "feat(weapons): add 3D ocular lens metadata and non-fullscreen ADS zoom calibration"`

---

### Task 2: Rebuild Flagship Rifles (`ak12_2023`, `m4a1_block2`) onto the Canonical CoD/TACZ Bone Skeleton

**Files:**
- Modify: `assets/weapons/ak12_2023/{ak12_2023.bbmodel,ak12_2023.geo.json,ak12_2023.png,ak12_2023.sector0.json}`
- Modify: `assets/weapons/m4a1_block2/{m4a1_block2.bbmodel,m4a1_block2.geo.json,m4a1_block2.png,m4a1_block2.sector0.json}`
- Test: `client/src/test/java/com/sector0/client/weapon/WeaponOpticAndRigTest.java`

**Interfaces:**
- Consumes: `blockbench-mcp-modeling` and `modeling-military-blockbench` skills, `GeoModelLoader`, `WeaponAssetRegistry`.
- Produces:
  - Both `.geo.json` files (`32 u = 1 m`) containing `450..650` cubes each, pixel-art `NEAREST` textures (`512×512`), zero z-fighting, and the exact canonical bone tree required by Block 2:
    `root` → `camera`, `right_arm_root` → `right_forearm`, `left_arm_root` → `left_forearm`, `weapon_root` → `weapon_body` → (`receiver`, `top_cover`, `handguard`, `barrel_assembly`, `stock`, `pistol_grip`, `irons_front`, `irons_rear`, `bolt_carrier`, `charging_handle`, `trigger`, `fire_selector`, `mag_release`, `bullet_chamber`, `muzzle_point`, `eject_port`, `hand_right_ik`, `hand_left_ik`, `slot_optic`, `slot_muzzle`, `slot_underbarrel`, `slot_tactical_side`, `slot_mag`, `slot_mag_extra`) + M4-specific (`bolt_catch`, `eject_port_flap`).
  - Updated `.sector0.json` anchor coordinates matching exact bone pivots (`ads_iron_eye_offset_u`, `slot_*`, `muzzle_point`, `eject_port`, `hand_right_ik`, `hand_left_ik`).

- [ ] **Step 1: Write failing structural contract tests in `WeaponOpticAndRigTest.java`**

Add tests checking BOTH `ak12_2023` and `m4a1_block2` loaded through `WeaponAssetRegistry`:
- `canonicalRifleSkeletonHasAllRequiredBonesAndTacDetailBudget()`:
  - Asserts cube count (via `GeoModel` quad count `/ 6`, or raw JSON cube count from classpath resource) is in `[450, 650]` for both `ak12_2023` and `m4a1_block2`.
  - Asserts every canonical bone listed in Interfaces exists in `geo.findBone(name)` and its parent chain matches (`right_forearm -> right_arm_root`, `left_forearm -> left_arm_root`, `weapon_body -> weapon_root -> root`, `camera -> root`, `slot_mag_extra -> weapon_body`, `bullet_chamber -> weapon_body`).
  - Asserts `m4a1_block2` also defines `bolt_catch` and `eject_port_flap`.
  - Asserts all bone pivots and baked vertices are finite and `slot_optic` lies centered on `x = 0` above the top rail (`y > 2.5u`).

- [ ] **Step 2: Run test to verify it fails on the legacy 166/171-cube models**

Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.weapon.WeaponOpticAndRigTest.canonicalRifleSkeletonHasAllRequiredBonesAndTacDetailBudget" --no-daemon`
Expected: FAIL (legacy rifles have only ~166/171 cubes and lack `camera`, `right_arm_root`, `right_forearm`, `left_arm_root`, `left_forearm`, `weapon_root`, `bullet_chamber`, `slot_mag_extra`).

- [ ] **Step 3: Rebuild `ak12_2023` in Blockbench via MCP (read `modeling-military-blockbench` + `blockbench-mcp-modeling` first)**

Build `ak12_2023` at `32 u = 1 m` (`~0.945 m` overall length, forward `-Z`, muzzle around `z = -19.85u`, pistol grip at origin) with:
- Chamfered/octagonal barrel + gas block + muzzle lug, AK-12 obr. 2023 free-float handguard with M-LOK/Picatinny rails, ribbed top cover with full-length Picatinny rail, detailed AK-12 receiver with ambidextrous fire selector, ergonomic pistol grip + trigger guard + curved trigger, telescoping AK-12 EVO buttstock with cheek weld & rubber buttpad, diopter rear sight & front sight tower, reciprocating `bolt_carrier` + right-side `charging_handle`, visible `bullet_chamber` round inside ejection recess, and all canonical anchor/arm/camera/slot bones (`450–650` cubes).
- Paint crisp layered pixel-art metal/polymer/parkerized textures (`512×512`), run `check_model` + `fix_z_fighting` + `inspect_model` screenshots (`read_file` verification!), save `.bbmodel` and export `.geo.json` + `.png`, and sync `ak12_2023.sector0.json`.

- [ ] **Step 4: Rebuild `m4a1_block2` in Blockbench via MCP**

Build `m4a1_block2` at `32 u = 1 m` (`~0.838 m` overall length, 14.5" barrel, forward `-Z`) with:
- Octagonal 14.5" barrel + low-profile gas block + Daniel Defense RIS II quad-rail handguard (FDE/dark earth accent + crisp rail slots), detailed forged AR-15 upper/lower receiver with shell deflector, forward assist, hinged `eject_port_flap`, left-side `bolt_catch` paddle, T-style `charging_handle`, reciprocating `bolt_carrier` with visible `bullet_chamber` round, SOPMOD crane stock + buffer tube, ergonomic pistol grip + trigger guard, flip-up KAC `irons_front`/`irons_rear` (cleanly folding `-90°` under optics!), and all canonical anchor/arm/camera/slot bones (`450–650` cubes).
- Paint layered pixel-art black anodized + FDE RIS II textures (`512×512`), run `check_model` + `fix_z_fighting` + `inspect_model` screenshots (`read_file` verification!), save `.bbmodel` and export `.geo.json` + `.png`, and sync `m4a1_block2.sector0.json`.

- [ ] **Step 5: Run tests and commit**

Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.weapon.WeaponOpticAndRigTest" --tests "com.sector0.client.CreativeInventoryParityTest" --no-daemon`
Expected: PASS.
Commit: `git add assets/weapons/ak12_2023 assets/weapons/m4a1_block2 client/src/test/java/com/sector0/client/weapon/WeaponOpticAndRigTest.java; git commit -m "feat(weapons): rebuild AK-12 and M4A1 models onto canonical CoD/TACZ skeleton"`

---

### Task 3: Rebuild Hollow 3D Optics (`1P87`, `EOTech`, `1P78`, `ACOG`) & Upgrade Attachments/Magazines in Blockbench

**Files:**
- Modify: `assets/weapons/attachments/optic_{1p87,eotech_exps3,1p78_kashtan,acog_ta31}/*`
- Modify: `assets/weapons/attachments/{mag_ak12_30,mag_ak_6l31_60,mag_pmag_30,mag_surefire_60}/*`
- Modify: `assets/weapons/attachments/{muzzle_ak12_brake,muzzle_ak12_suppressor,muzzle_m4_sf3p,muzzle_socom556_rc2}/*`
- Modify: `assets/weapons/attachments/{grip_rk1_vert,grip_afg2_angled,tac_perst4,tac_peq15,tac_klesh2ps}/*`
- Test: `client/src/test/java/com/sector0/client/weapon/WeaponOpticAndRigTest.java`

**Interfaces:**
- Consumes: Task 1's `ocular_lens_radius_u`, Task 2's `slot_*` receiver rail dimensions (`32 u = 1 m`).
- Produces:
  - All 4 optics rebuilt to `80–160` cubes each with canonical bones: `root`, `mount`, `scope_body`, `ocular_rim`, `lens_rear`, `reticle_plane`, `eye_anchor` (plus `backup_eye_anchor` on `optic_acog_ta31`).
  - **Hollow bore guarantee:** `optic_1p78_kashtan` and `optic_acog_ta31` construct their optical tubes from 8 perimeter angled panels (octagonal tube) with ZERO opaque geometry intersecting the open cylinder centered on `lens_rear` of radius `0.85 * ocular_lens_radius_u` along the tube axis `-Z`.
  - Upgraded magazines (`follower`, `spring_marker`, `round_top_1`, `round_top_2`), muzzles (`muzzle_tip`), grips (`hand_left_ik`), and tactical blocks matching the upgraded rifle detail level.

- [ ] **Step 1: Write failing hollow-bore & attachment contract tests in `WeaponOpticAndRigTest.java`**

Add two tests:
1. `opticsHaveCanonicalBonesAndDetailBudget()`: asserts all 4 optics (`optic_1p87`, `optic_eotech_exps3`, `optic_1p78_kashtan`, `optic_acog_ta31`) have cube count in `[80, 160]` and define `mount`, `scope_body`, `ocular_rim`, `lens_rear`, `reticle_plane`, `eye_anchor` (plus `backup_eye_anchor` on `optic_acog_ta31`).
2. `magnifiedOpticsHaveUnobstructedCircularBore()`: resolves all baked quads of `optic_1p78_kashtan` and `optic_acog_ta31` in raw geo space, traces 9 parallel rays along `-Z` through `lens_rear` (center + 8 ring points at radius `0.80 * ocular_lens_radius_u`), and asserts **0 opaque quad intersections** (proving the tube is genuinely hollow end-to-end!). Also asserts all muzzles expose `muzzle_tip`, both grips expose `hand_left_ik`, and all 4 mags expose `follower`, `round_top_1`, `round_top_2`.

- [ ] **Step 2: Run tests to verify failure on legacy solid-tube optics**

Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.weapon.WeaponOpticAndRigTest" --no-daemon`
Expected: FAIL (legacy `optic_1p78_kashtan` / `optic_acog_ta31` have 31–32 cubes, lack `ocular_rim`/`lens_rear`, and have solid blocks blocking the bore).

- [ ] **Step 3: Rebuild all 4 optics in Blockbench via MCP**

- `optic_1p78_kashtan` (`~110–145` cubes): Picatinny rail mount + genuine hollow 8-panel octagonal prism tube + angled windage/elevation turrets + tapered rubber eyecup rim (`ocular_rim`) + open circular `lens_rear` (`radius = 0.72u`) + `reticle_plane` + `eye_anchor`.
- `optic_acog_ta31` (`~125–155` cubes): TA51 Picatinny clamp + sculpted ACOG prism housing built as a genuine hollow 8-panel octagonal tube + signature red fiber-optic collector tube (`fiber_tube_red`) on top + backup micro-irons (`backup_eye_anchor` centered cleanly on top!) + `ocular_rim` + open circular `lens_rear` (`radius = 0.68u`) + `reticle_plane` + `eye_anchor`.
- `optic_1p87` (`~85–110` cubes): Valday shrouded rectangular-arched collimator with open sight window, battery compartment, brightness dial, `lens_rear`/`reticle_plane`/`eye_anchor`.
- `optic_eotech_exps3` (`~95–120` cubes): EXPS3 QD throw-lever base + wide protective aluminum hood with open rectangular window + side buttons + `lens_rear`/`reticle_plane`/`eye_anchor`.
Inspect every optic via `inspect_model` + `read_file` from rear-eye view to visually confirm clean sight picture through the hollow tube!

- [ ] **Step 4: Upgrade magazines, muzzles, grips, and tactical modules in Blockbench via MCP**

Upgrade proportions, chamfers, ribs, and pixel-art shading across the 4 magazines, 4 muzzles (`muzzle_ak12_suppressor` & `muzzle_socom556_rc2` octagonal tubes with QD collars), 2 grips (`grip_rk1_vert`, `grip_afg2_angled`), and 3 tactical blocks (`tac_perst4`, `tac_peq15`, `tac_klesh2ps`), preserving exact docking alignment on both `ak12_2023` and `m4a1_block2` `slot_*` anchors. Run `check_model` + `fix_z_fighting` on each.

- [ ] **Step 5: Run tests and commit**

Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.weapon.WeaponOpticAndRigTest" --tests "com.sector0.client.CreativeInventoryParityTest" --no-daemon`
Expected: PASS.
Commit: `git add assets/weapons/attachments client/src/test/java/com/sector0/client/weapon/WeaponOpticAndRigTest.java; git commit -m "feat(weapons): rebuild hollow 3D optics and upgraded modular attachments"`

---

### Task 4: Non-Fullscreen 3D Ocular Scope Renderer & Bone-Driven ADS Alignment

**Files:**
- Modify: `client/src/main/java/com/sector0/client/weapon/WeaponOpticReticleRenderer.java:1-293`
- Modify: `client/src/main/java/com/sector0/client/weapon/WeaponWorldRenderer.java:340-673, 1384-1408`
- Modify: `client/src/main/java/com/sector0/client/weapon/WeaponClientState.java` (projected lens circle fields/accessors)
- Modify: `client/src/test/java/com/sector0/client/weapon/WeaponCustomizeSlotResolverTest.java:185-205`
- Test: `client/src/test/java/com/sector0/client/weapon/WeaponOpticAndRigTest.java`

**Interfaces:**
- Consumes: Task 1's `AttachmentDef.ocularLensRadiusU()` & `adsEyeReliefZM()`, Task 3's `lens_rear`, `reticle_plane`, `eye_anchor`, `backup_eye_anchor` bones.
- Produces:
  - `WeaponOpticReticleRenderer.isMagnifiedOcular3DActive(String opticId, boolean backupIronsActive, float adsProgress01, boolean customizeMode)` (`boolean`: true when magnified scope is in ADS > `0.15f` and not backup irons / not customize — **never hides the 3D weapon!**).
  - `WeaponOpticReticleRenderer.computeEyeReliefShadowOffset(float lagYawDeg, float lagPitchDeg, float springYawDeg, float springPitchDeg, float adsProgress01, float lensRadiusM)` → `EyeReliefShadowParams(float offXM, float offYM, float innerClearRadiusM, float alpha01)` (clamped finite values; guarantees readable center aperture once settled in ADS).
  - `WeaponOpticReticleRenderer.submitFirstPersonMagnifiedOcularScope(PoseStack, SubmitNodeCollector, String opticId, Matrix4f opticRootMeterMat, Matrix4f lensRearGeo, Matrix4f reticleGeo, float lensRadiusM, EyeReliefShadowParams shadow, boolean nvgActive, float adsProgress01)` (16-segment circular-clipped BDC reticle + crescent eye-relief shadow ring inside `lens_rear`, zero GL11 stencil).
  - `WeaponWorldRenderer.resolveAdsEyeTransformMeters(WeaponModelAssets rifleAssets, WeaponModelAssets opticAssets, AttachmentDef opticDef, boolean backupIrons)` → `Vector3f(adsX, adsY, adsZ)` (pure static method reading `slot_optic` + `eye_anchor`/`backup_eye_anchor` + `adsEyeReliefZM`, with safe iron-sight fallback).
  - `WeaponClientState`: `updateProjectedOcularLens(float screenU, float screenV, float radiusNormY, boolean visible)`, `clearProjectedOcularLens()`, `float lensScreenU()`, `float lensScreenV()`, `float lensScreenRadiusY()`, `boolean isLensProjectedVisible()` (consumed by Task 5).

- [ ] **Step 1: Write failing unit tests for 3D ocular scope behavior, eye-relief math, backup irons, and fallback safety**

Add to `WeaponOpticAndRigTest.java`:
1. `magnifiedOcularNeverHides3DWeaponAndActivatesSmoothly()`: asserts `WeaponOpticReticleRenderer.isMagnifiedScopeOverlayActive(...)` is removed or always returns `false` (no 2D fullscreen hide!), while `isMagnifiedOcular3DActive("optic_acog_ta31", false, 0.85f, false)` is `true` and `isMagnifiedOcular3DActive("optic_1p78_kashtan", false, 0.25f, false)` is `true`.
2. `eyeReliefShadowClampsGracefullyAndGuardsNonFinite()`: passes extreme recoil/lag (`50 deg`), `NaN`/`Infinity`, and settled ADS (`ads=1.0, zero recoil`) into `computeEyeReliefShadowOffset(...)`; asserts all outputs are finite, settled `innerClearRadiusM >= lensRadiusM * 0.92f` (full open sight picture), extreme recoil keeps `offX/offY` clamped `<= lensRadiusM * 0.65f` (never blacking out permanently or exploding).
3. `acogBackupIronsDisablesMagnifiedOcularAndUsesBackupAnchor()`: asserts `isMagnifiedOcular3DActive("optic_acog_ta31", true, 1.0f, false)` is `false` and `resolveAdsEyeTransformMeters(..., backupIrons=true)` produces a higher Y alignment (`backup_eye_anchor` above `eye_anchor`) and wider Z eye relief than `backupIrons=false`.
4. `adsEyeResolverFallsBackCleanlyWithoutOpticOrMissingBones()`: calls `resolveAdsEyeTransformMeters` with `opticAssets=null` and with a dummy `GeoModel` lacking `eye_anchor`; asserts finite non-throwing fallback to `ads_iron_eye_offset_u`.

Also update `WeaponCustomizeSlotResolverTest.java:185-196` to test `isMagnifiedOcular3DActive` instead of the removed fullscreen overlay predicate.

- [ ] **Step 2: Run tests to verify failure**

Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.weapon.WeaponOpticAndRigTest" --tests "com.sector0.client.weapon.WeaponCustomizeSlotResolverTest" --no-daemon`
Expected: FAIL (methods not defined / old `isMagnifiedScopeOverlayActive` still hiding weapon).

- [ ] **Step 3: Implement 3D ocular reticle + eye-relief shadow in `WeaponOpticReticleRenderer.java`**

- Remove `renderMagnifiedScopeReticle` 2D HUD fullscreen blit from `renderHudScopeAndIrisFallback` (keep `renderIrisHudGlareFallback` intact, and retain only the tiny bottom-edge ACOG `4× [Колесо / LCtrl+ПКМ: 1×]` control hint when `isMagnifiedOcular3DActive("optic_acog_ta31", ...)` and `adsProgress01 >= 0.72f`).
- Add `EyeReliefShadowParams`, `isMagnifiedOcular3DActive`, `computeEyeReliefShadowOffset`, and `submitFirstPersonMagnifiedOcularScope`:
  - Builds a 16-slice radial fan / clipped quad inside `lens_rear`'s local circular radius `lensRadiusM` for the parallax-free BDC reticle texture (`RETICLE_1P78` / `RETICLE_ACOG`, clipped radially against `r <= lensRadiusM` so reticle ticks never bleed outside the 3D scope tube; dimmed & green-tinted under NVG).
  - Builds a 24-segment opaque-to-translucent black annulus between the outer `lensRadiusM` ring and the dynamically shifted inner `innerClearRadiusM` eye-box circle `(offXM, offYM)` clamped inside `lensRadiusM`, creating realistic CoD/TACZ eye-relief shadow crescent during ADS entry, movement, and recoil!

- [ ] **Step 4: Wire bone-driven ADS alignment & lens projection in `WeaponWorldRenderer.java` and `WeaponClientState.java`**

- Delete `hideForMagnifiedScope` branch in `WeaponWorldRenderer.submitFirstPersonWeapon` so the base rifle, all attachments, hollow scope housing, and 1P hands ALWAYS render during ADS.
- Replace hardcoded `resolveAdsEyeOffsetMetersY` with `resolveAdsEyeTransformMeters(...)` so `adsX/adsY/adsZ` align the player's eye dead-center through `eye_anchor` (or `backup_eye_anchor` for ACOG 1×) at `adsEyeReliefZM` (~34–42% viewport height ocular diameter!).
- For `AttachSlotKind.OPTIC`: when `isMagnifiedOcular3DActive(...)` is true, submit `WeaponOpticReticleRenderer.submitFirstPersonMagnifiedOcularScope(...)` using `lens_rear`, `reticle_plane`, and `ocularLensRadiusU() * WEAPON_1P_SCALE / unitsPerMeter`.
- Project `lens_rear` center and edge point `(center + up * lensRadiusM)` through the 70° hand projection into normalized screen coordinates `(lensU, lensV, lensRadiusNormY)` and store via `ws.updateProjectedOcularLens(...)` (clearing when not in magnified ADS).

- [ ] **Step 5: Run tests and commit**

Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.weapon.*" --no-daemon`
Expected: PASS.
Commit: `git add client/src/main/java/com/sector0/client/weapon/WeaponOpticReticleRenderer.java client/src/main/java/com/sector0/client/weapon/WeaponWorldRenderer.java client/src/main/java/com/sector0/client/weapon/WeaponClientState.java client/src/test/java/com/sector0/client/weapon/WeaponOpticAndRigTest.java client/src/test/java/com/sector0/client/weapon/WeaponCustomizeSlotResolverTest.java; git commit -m "feat(optics): render non-fullscreen 3D ocular scope reticle and dynamic eye-relief shadow"`

---

### Task 5: Update `s0_weapon_fx.fsh` & `WeaponShaderBridge` — Remove Fullscreen Blackout, Add Lens Chromatic Rim & Depth-Guarded Peripheral DoF

**Files:**
- Modify: `client/src/main/resources/assets/sector0/shaders/post/s0_weapon_fx.fsh:14-27, 211-227`
- Modify: `client/src/main/java/com/sector0/client/weapon/WeaponShaderBridge.java:47-166, 235-264, 420-439, 580-596`
- Modify: `client/src/main/java/com/sector0/client/render/Sector0WorldRenderer.java:4747-4784`
- Modify: `client/src/main/java/com/sector0/client/render/Sector0ShaderConfig.java` (add `scopePeripheralDofEnabled()` / `setScopePeripheralDofEnabled(boolean)`, persisted as `"scopePeripheralDof"`, default `true`, reset in `resetDefaults()`)
- Test: `client/src/test/java/com/sector0/client/weapon/FlashlightGlareSolverTest.java`

**Interfaces:**
- Consumes: Task 4's `WeaponClientState.lensScreenU()`, `lensScreenV()`, `lensScreenRadiusY()`, `isLensProjectedVisible()`; `Sector0ShaderConfig.tier()`, `Sector0ShaderConfig.scopePeripheralDofEnabled()`.
- Produces:
  - Keeps `WeaponShaderBridge.UBO_SIZE_BYTES == 192` (`12 × vec4`) unchanged; `WeaponFxUniforms.isActive()` also returns `true` when `chromaticEdge > 0.0004f`.
  - `ScopeParams` (`vec4`) layout: `x = lensScreenU`, `y = lensScreenV`, `z = lensScreenRadiusY` (`0.0` when not in magnified ADS, `0.05..0.45` when visible), `w = chromaticEdge` (`0.0` at `ShaderTier.OFF`, `0.0..0.015` when visible on `LOW/MEDIUM/HIGH`).
  - `Glare1.z` (`scopeVignette01` slot, repurposed as peripheral DoF strength): `0.0..0.45`, strictly `0.0` at `ShaderTier.OFF` or when `scopePeripheralDofEnabled() == false` — NEVER turns the outer screen black!
  - `WeaponShaderBridge.computeScopePeripheralDof01(float adsProgress01, ShaderTier tier, boolean enabled)` (`float`).

- [ ] **Step 1: Write failing tests in `FlashlightGlareSolverTest.java`**

Add `weaponFxShaderRemovesFullscreenBlackoutAndGuardsForegroundDof()`:
- Reads `client/src/main/resources/assets/sector0/shaders/post/s0_weapon_fx.fsh` from classpath/file and asserts:
  - It does **NOT** contain the old fullscreen dark mask `vec3(0.015, 0.018, 0.022)` / `outerTube * 0.94`.
  - It contains a foreground depth guard (`MainDepthSampler` / `linearizeViewZ`) inside the peripheral DoF branch so foreground 3D gun/scope geometry (`viewZ <= 1.25`) is never blurred and never bleeds halos into adjacent background pixels!
- Asserts `WeaponShaderBridge.UBO_SIZE_BYTES == 192`, `UBO_VEC4_COUNT == 12`, and `WeaponShaderBridge.computeScopePeripheralDof01(adsProgress01, tier, configEnabled)` returns `0.0f` for `ShaderTier.OFF`, `0.0f` for `ads <= 0.65f`, `0.0f` when config disabled, and `<= 0.45f` at `ads == 1.0f` on `ShaderTier.HIGH`.

- [ ] **Step 2: Run test to verify failure**

Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.weapon.FlashlightGlareSolverTest" --no-daemon`
Expected: FAIL (`s0_weapon_fx.fsh` still contains `vec3(0.015, 0.018, 0.022)` and `computeScopePeripheralDof01` doesn't exist).

- [ ] **Step 3: Update `s0_weapon_fx.fsh`, `WeaponShaderBridge.java`, `Sector0ShaderConfig.java`, and `Sector0WorldRenderer.java`**

- In `s0_weapon_fx.fsh`:
  - Update the early-out check (line 96) to also require `ScopeParams.w <= 0.0004` so subtle glass chromatic rim still runs when `scopePeripheralDofEnabled()` is `false` on `LOW/MEDIUM/HIGH`.
  - Update the flashlight/IR spotlight FOV reconstruction (line 146) from `mix(0.7002, 0.24, scopeVig)` to `mix(0.7002, 0.26, step(0.04, ScopeParams.z))` so NVG IR flood stays geometrically aligned while scoped even at `ShaderTier.OFF`.
  - In section `// 4) Non-fullscreen 3D ocular lens rim chromatic aberration + depth-guarded peripheral DoF`:
    - Remove `innerShadow` and `outerTube` blackout completely.
    - When `ScopeParams.z > 0.04`: compute `rScope = length((texCoord - ScopeParams.xy) * vec2(aspect, 1.0))` and `lensR = clamp(ScopeParams.z, 0.05, 0.45)`.
    - Inside `rScope <= lensR`: apply crisp subtle radial chromatic dispersion only in the thin outer glass bevel `smoothstep(lensR * 0.78, lensR, rScope) * clamp(ScopeParams.w, 0.0, 0.015)`.
    - Outside `rScope > lensR * 1.04` when `scopeDof > 0.002`: check `MainDepthSampler` at center (`centerZ > 1.25` or sky) AND per-tap (`tapZ > 1.25` or sky) so the foreground 3D scope housing, receiver, and hands are **never blurred** and **never bleed halos** into the background; accumulate weighted 8-tap radial bokeh blur with `blurMix = clamp(scopeDof, 0.0, 0.45) * smoothstep(lensR * 1.04, lensR * 1.38, rScope)`.
- In `Sector0ShaderConfig.java`: add `scopePeripheralDofEnabled()` / `setScopePeripheralDofEnabled(boolean)` persisted under `"scopePeripheralDof"` (default `true`, reset in `resetDefaults()`).
- In `WeaponShaderBridge.java`: add `computeScopePeripheralDof01(float adsProgress01, ShaderTier tier, boolean enabled)`, check `chromaticEdge > 0.0004f` in `WeaponFxUniforms.isActive()`, and update `updateFrameState` bounds for `lensScreenU/V` (`0.05..0.95`), `lensScreenRadiusY` (`0.0..0.45`, `0.0` when inactive), and `chromaticEdge` (`0.0..0.015`).
- In `Sector0WorldRenderer.java:4747-4784`: read the live projected `lensScreenU/V/RadiusY` from `WeaponClientState` when `isLensProjectedVisible()` (else pass `(0.5f, 0.5f, 0.0f, 0.0f)`), compute `scopeDof = WeaponShaderBridge.computeScopePeripheralDof01(ws.adsProgress01(), Sector0ShaderConfig.tier(), Sector0ShaderConfig.scopePeripheralDofEnabled())` and `chrom = (Sector0ShaderConfig.tier() != ShaderTier.OFF && ws.isLensProjectedVisible()) ? 0.0045f : 0.0f`, and pass to `WeaponShaderBridge.updateFrameState(...)`.

- [ ] **Step 4: Run tests and commit**

Run: `cd client; .\gradlew.bat test --tests "com.sector0.client.weapon.FlashlightGlareSolverTest" --tests "com.sector0.client.weapon.*" --no-daemon`
Expected: PASS.
Commit: `git add client/src/main/resources/assets/sector0/shaders/post/s0_weapon_fx.fsh client/src/main/java/com/sector0/client/weapon/WeaponShaderBridge.java client/src/main/java/com/sector0/client/render/Sector0WorldRenderer.java client/src/main/java/com/sector0/client/render/Sector0ShaderConfig.java client/src/test/java/com/sector0/client/weapon/FlashlightGlareSolverTest.java; git commit -m "feat(shaders): replace fullscreen scope blackout with 3D lens rim and depth-guarded peripheral DoF"`

---

### Task 6: Full Block 1 Regression Suite & Live GPU QA (`sector0-qa` MCP)

**Files:**
- Verify all Block 1 artifacts (no new files unless bugfix needed during QA).

**Interfaces:**
- Consumes: Completed Tasks 1–5, `sector0-qa` MCP tools (`qa_start_server`, `qa_spawn_client`, `qa_connect`, `qa_command`, `qa_control`, `qa_screenshot`, `qa_stop_client`, `qa_stop_server`).
- Produces: Green Rust & Java builds + visually inspected GPU screenshots proving all Block 1 goals and zero regressions.

- [ ] **Step 1: Run full Rust verification suite**

Run:
```powershell
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --bin sector0_server
```
Expected: All commands exit 0 with zero warnings and zero failures.

- [ ] **Step 2: Run full Java client verification suite**

Run:
```powershell
cd client; .\gradlew.bat test jar --rerun-tasks --no-daemon
```
Expected: `BUILD SUCCESSFUL` with all unit tests (including `WeaponOpticAndRigTest`, `WeaponCustomizeSlotResolverTest`, `FlashlightGlareSolverTest`, `CreativeInventoryParityTest`) passing.

- [ ] **Step 3: Execute live GPU QA via `sector0-qa` MCP and inspect screenshots via `read_file`**

Start server + QA client (`Player375`, retry `qa_connect` once on transient packet-125), equip and capture screenshots (inspecting EVERY screenshot with `read_file`!):
1. `ak12_2023` hipfire + `C` customize mode + F5 3rd-person view (verify high-detail voxel silhouette, clean textures, zero z-fighting, attachments docked cleanly).
2. `m4a1_block2` hipfire + `C` customize mode + iron-sight ADS + flipped irons under optics.
3. `optic_1p78_kashtan` (2.8×) full ADS — verify 3D hollow scope housing + rifle top + peripheral world stay 100% visible around the lens (NO black fullscreen overlay!), circularly clipped BDC reticle crisp inside lens, and dynamic eye-relief crescent visible on movement/fire.
4. `optic_acog_ta31` (4.0×) full ADS + `1×` backup top irons toggle + `K` infantry NVG toggle (verify clean compatibility with NVG and no white/black screen artifacts).
5. `optic_1p87` and `optic_eotech_exps3` ADS (verify clean parallax-free collimator window).

- [ ] **Step 4: Clean shutdown of QA instances & final verification**

Call `qa_stop_client` and `qa_stop_server` (always required by `AGENTS.md`). Confirm `git status --short` contains only clean committed Block 1 changes (and untouched pre-existing WIP crew audio files).
