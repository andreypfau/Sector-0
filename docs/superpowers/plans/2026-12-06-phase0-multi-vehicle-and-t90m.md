# Phase 0 (Multi-Vehicle Engine Prep) & Phase 1 (T-90M Proryv) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use `superpowers:subagent-driven-development` (recommended) or `superpowers:executing-plans` to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking. For Tasks 4–5 (Blockbench 3D modeling & texturing), ALSO load and follow `modeling-military-blockbench` and `blockbench-mcp-modeling`.

**Goal:** Remove all remaining `m1a2_sepv3_abrams` hardcodes across Rust server/ballistics and Fabric client (Phase 0), then build, texture, armor-mark, export, and verify the **T-90M «Прорыв»** (`t90m_proryv`) in Blockbench + Sector-0 (Phase 1) as the first new tank alongside M1A2 SEPv3 Abrams.

**Architecture:** Phase 0 keeps changes minimal and strictly data-driven across three isolated boundaries: `sector0_ballistics` (3-crew autoloader reload fix), `sector0_server` (directory-scanned `VehicleCatalog`, parameterized `/s0 spawn`/`target`/`ammo`, momentum-derived recoil), and `client/` (spec-driven HUD/keybinds for up to 4 ammo slots, `ShellKind` tracer/tag lookup, dynamic blowout origin, basic engine audio pitch profile). Phase 1 adds `assets/vehicles/t90m_proryv/` using the two-stage Blockbench MCP hard gate + `sector0_armor_editor.js` plugin, automatically bundled into the Fabric client by `client/build.gradle`. Follow-on tanks (`leopard_2a7v`, `t72b3`, `t55am`) repeat Tasks 4–6 in separate plans once T-90M is verified live.

**Tech Stack:** Rust `nightly-2026-09-02` (`cargo test --workspace`), Java 25 / Fabric Loom (`./gradlew test` in `client/`), Blockbench MCP (`geckolib_model`, `16 u = 1 m`), `tools/blockbench-plugin/sector0_armor_editor.js`.

**Spec:** [2026-12-06-tank-roster-and-mechanics-spec.md](../specs/2026-12-06-tank-roster-and-mechanics-spec.md)

## Global Constraints
- **Zero fork of `PfauLabs/mcrs`**; all pure simulation crates (`sector0_data`, `sector0_ballistics`, `sector0_vehicle_physics`, `sector0_protocol`, `sector0_medical`, `sector0_destruct`) must not depend on `bevy`, `tokio`, or `mcrs_*`.
- **No panics in non-test Rust:** `unwrap()`, `expect()`, `panic!()`, and unchecked indexing are forbidden outside `#[cfg(test)]`; guard all floats against `NaN`/`Inf`.
- **Coordinates & visual contract:** `16 u = 1 m`, forward `-Z`, right `+X` (editor) / mirrored in `.geo.json`, bottom `y = 0`; strict pixel-art voxel Minecraft aesthetic (`finish: "pixel", blur: 0`, cubes + rotated groups only, never `add_mesh`).
- **Two-stage Blockbench review gate:** never pack UV or texture T-90M before Milestone 1 grey model passes `compare_reference >= 85%`, `check_model`, `check_sides`, turret/gun clearance check, and explicit user `request_review` approval.
- **Keep existing uncommitted `client/` edits intact:** check `git status` and do not revert unrelated working-tree changes unless requested by the user.

## Review Focus
1. **Corrupt or partial vehicle directory in `assets/vehicles/`:** a malformed `.sector0.json`, missing `.geo.json`, or failed `validate_vehicle_against_geo` in one subfolder must log an error and skip only that vehicle while keeping valid vehicles (including Abrams fallback) operational without panicking (pinned in Task 2).
2. **3-crew autoloader vs 4-crew manual loader edge cases:** a 3-crew tank (no `ModuleKind::Loader`) must have `reload_time_mult == 1.0` alive and get knocked out when 2 of 3 crew die (`surviving_crew_count() < 2`), while a 4-crew tank with a dead `Loader` must still get `reload_time_mult == 2.0` (pinned in Task 1).
3. **4-slot ammo & no-RCWS safety across client/server:** selecting slot `3` (4th shell, needed for T-55AM) or switching to a shell ID not in Abrams (`3bm60_apfsds`, `br412d_aphe`) must work end-to-end without clamping to 3 or throwing `IndexOutOfBoundsException`, and a tank with `rcws_yaw_bone = null` must render and drive cleanly (pinned in Tasks 2 & 3).
4. **Dynamic blowout flame origin & HUD tint:** a blowout rack with any ID/bone/coords (e.g. T-90M or Leopard 2A7V bustle) must emit flame from that module's upper roof face and mark that module destroyed during `FLAG_BLOWOUT_VENTING`, instead of Abrams' hardcoded `[0, 38.9, 28.8]` (pinned in Task 3).
5. **T-90M geometry/ballistics fidelity:** `t90m_proryv` must pass `validate_vehicle_against_geo` with 6 roadwheels, 3 crew, Relikt ERA plates stopping HEAT / degrading on hit, carousel penetration triggering `TurretToss`, and intact-blast-door bustle hit triggering `Blowout` (pinned in Tasks 4–6).

---

### Task 1: Fix 3-Crew Autoloader Reload Multiplier in `sector0_ballistics` (P0-3)

**Files:**
- Modify: `crates/sector0_ballistics/src/damage.rs:248-285`
- Test: `crates/sector0_ballistics/tests/war_thunder_ballistics.rs`

**Interfaces:**
- Consumes: `VehicleDamageState::modules` (`Vec<ModuleRuntimeState>`), `ModuleKind::Loader`
- Produces: updated `VehicleDamageState::firepower_factors(&self) -> VehicleFirepowerFactors` where `reload_time_mult` is `1.0` when the vehicle defines no `ModuleKind::Loader` module (autoloader), `1.0` when a `Loader` exists and is alive, and `2.0` only when a `Loader` exists in `self.modules` and is dead/destroyed.

- [ ] **Step 1: Write failing tests in `crates/sector0_ballistics/tests/war_thunder_ballistics.rs`**

Add test `autoloader_three_crew_tank_has_no_loader_reload_penalty_and_knocks_out_below_two_crew`:
- Build a 3-crew `VehicleSpec` (cloned from Abrams, removing the `loader` module so only `driver`, `gunner`, `commander` remain).
- Assert `VehicleDamageState::new(&spec).firepower_factors().reload_time_mult == 1.0`.
- Destroy `commander` (2 crew left: driver + gunner) -> assert `!state.knocked_out` and `reload_time_mult == 1.0`.
- Destroy `gunner` (1 crew left) -> run `step_damage_timers` or damage update -> assert `state.knocked_out`.
- Also verify 4-crew Abrams with destroyed `loader` still yields `reload_time_mult == 2.0`.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p sector0_ballistics autoloader_three_crew_tank`
Expected: FAIL — `reload_time_mult` is `2.0` instead of `1.0`.

- [ ] **Step 3: Update `VehicleDamageState::firepower_factors` in `crates/sector0_ballistics/src/damage.rs`**

Compute `let has_loader_module = self.modules.iter().any(|m| m.kind == ModuleKind::Loader);` and set:
`let reload_time_mult = if !has_loader_module || loader_alive { 1.0 } else { 2.0 };`

- [ ] **Step 4: Run `sector0_ballistics` tests**

Run: `cargo test -p sector0_ballistics`
Expected: PASS (all existing + new autoloader test pass).

- [ ] **Step 5: Commit**

```powershell
git add crates/sector0_ballistics/src/damage.rs crates/sector0_ballistics/tests/war_thunder_ballistics.rs
git commit -m "fix(ballistics): do not apply 2x reload penalty to autoloader vehicles without loader"
```

---

### Task 2: Multi-Vehicle Server Catalog, `/s0` Commands & Shell-Derived Recoil (P0-1, P0-2, P0-6)

**Files:**
- Modify: `crates/sector0_server/src/vehicle_plugin.rs:57-105, 1930-1945`
- Modify: `crates/sector0_server/src/commands.rs:38-145, 167-273`
- Test: `crates/sector0_server/tests/proving_ground_e2e.rs` (or unit tests inside `vehicle_plugin.rs` / `commands.rs`)

**Interfaces:**
- Produces:
  - `VehicleCatalog::load_from_dir(dir: &Path) -> Self` (scans each `<dir>/<id>/<id>.sector0.json` + `<id>.geo.json`, parses and validates with `validate_vehicle_against_geo`, skips invalid entries with `bevy_log::error!`, guarantees embedded `m1a2_sepv3_abrams` fallback if missing).
  - `VehicleCatalog::ids(&self) -> Vec<&str>` (sorted list of loaded vehicle IDs for command feedback).
  - `pub fn main_cannon_recoil_impulse_kn_s(shell: &ShellDef) -> f32` returning `(shell.mass_kg * shell.muzzle_velocity_mps * 0.00175).clamp(12.0, 42.0)` (finite-guarded fallback `30.0`).
  - `resolve_ammo_slot_for_spec(spec: &VehicleSpec, arg: &str) -> Option<u8>` matching numeric index (`"0"`..`"N-1"`), exact shell ID (case-insensitive), or `ShellKind` name (`"apfsds"`, `"heat"`, `"he"`, `"aphe"`, `"bullet"`).
  - `/s0 spawn [vehicle_id]` and `/s0 target [vehicle_id]` accepting an optional `StringArgument::Word` (defaulting to `"m1a2_sepv3_abrams"`).

- [ ] **Step 1: Write failing unit tests for catalog scanning, shell resolution, and recoil scaling**

Add tests:
- `catalog_loads_valid_vehicles_and_skips_corrupt_sibling_dir`: creates temp dir with one valid vehicle copy (renamed ID `test_tank`) and one corrupt sibling dir (`broken_tank` with bad JSON), asserts `VehicleCatalog::load_from_dir` contains both `test_tank` and fallback `m1a2_sepv3_abrams` without panicking.
- `resolve_ammo_slot_matches_index_id_and_shell_kind`: verifies `"3bm60_apfsds"`, `"apfsds"`, `"0"`, `"br412d_aphe"`, `"aphe"`, `"3"` all resolve correctly for a 4-shell main cannon, and out-of-range `"9"` returns `None`.
- `recoil_impulse_scales_with_shell_momentum`: verifies 100mm APHE (`~16 kg * 887 m/s`) yields lower impulse than 120mm/125mm APFSDS, and `NaN` falls back to `30.0`.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p sector0_server catalog_loads_valid_vehicles`
Expected: FAIL (missing `load_from_dir`, `resolve_ammo_slot_for_spec`, `main_cannon_recoil_impulse_kn_s`).

- [ ] **Step 3: Implement `VehicleCatalog::load_from_dir`, `ids()`, `main_cannon_recoil_impulse_kn_s`, and `/s0` command updates**

- In `crates/sector0_server/src/vehicle_plugin.rs`: implement `VehicleCatalog::load_from_dir` (called by `load_default()` with `Path::new("assets/vehicles")`), `ids()`, and replace hardcoded `MAIN_CANNON_RECOIL_KN_S` at the `apply_recoil_impulse` call with `main_cannon_recoil_impulse_kn_s(shell)`.
- In `crates/sector0_server/src/commands.rs`: add optional `spawn_id` and `target_id` `StringArgument::Word` nodes under `spawn` and `target` literals; on unknown ID return `CommandFailure` listing `world.catalog.ids().join(", ")`; replace `parse_ammo_slot` with `resolve_ammo_slot_for_spec` using the seated vehicle's `spec`.

- [ ] **Step 4: Run full Rust workspace tests**

Run: `cargo test --workspace`
Expected: PASS across all crates (zero warnings/panics).

- [ ] **Step 5: Commit**

```powershell
git add crates/sector0_server/src/vehicle_plugin.rs crates/sector0_server/src/commands.rs
git commit -m "feat(server): dynamic VehicleCatalog loading, parameterized /s0 commands, and shell-scaled recoil"
```

---

### Task 3: Multi-Vehicle Fabric Client Fixes (P0-4, P0-5, P0-7 + 4 Ammo Slots)

**Files:**
- Modify: `client/src/main/java/com/sector0/client/hud/Sector0HudRenderer.java:906-930, 1451-1461`
- Modify: `client/src/main/java/com/sector0/client/input/Sector0Keybinds.java:196-225` (plus `prevAmmoSlotDown` field)
- Modify: `client/src/main/java/com/sector0/client/render/Sector0WorldRenderer.java:720-736`
- Modify: `client/src/main/java/com/sector0/client/vfx/Sector0ParticleEmitter.java:410-417`
- Modify: `client/src/main/java/com/sector0/client/hud/VehicleHologramRenderer.java:655-680`
- Modify: `client/src/main/java/com/sector0/client/audio/Sector0AudioEngine.java:50-199`
- Test: `client/src/test/java/com/sector0/client/` (add tests to existing HUD/Audio/VFX test files or create `MultiVehicleClientTest.java`)

**Interfaces:**
- Produces:
  - `Sector0HudRenderer.compactAmmoTag(VehicleSpec spec, String shellId)` returning `"APFSDS"`, `"HEAT"`, `"HE"`, `"APHE"`, or caliber string (`"12.7"`, `"7.62"`) from `spec.findShell(shellId)` -> `ShellKind` (fallback to uppercase prefix if shell not found); HUD supports up to `4` ammo pills and clamps `selectedSlot` to `Math.max(0, slotCount - 1)`.
  - `Sector0Keybinds` tracks hotkeys `1..4` (`MAX_AMMO_HOTKEYS = 4`).
  - `Sector0WorldRenderer.isHighExplosiveTracer(VehicleSpec spec, String shellId)` checking `ShellKind.HEAT || ShellKind.HE` first, falling back to existing string heuristic when `spec == null`.
  - `Sector0ParticleEmitter.resolveBlowoutAnchor(VehicleSpec spec)` finding the first `ModuleBoxDef` with `blowoutPanel() == true` and returning `(parentBone, [cx, cy + hy + 0.5f, cz])`, falling back to `("bustle", [0, 38.9, 28.8])`.
  - `VehicleHologramRenderer`: mark any `ModuleBoxDef` with `kind == AMMO_RACK && blowoutPanel` as `DESTROYED` when `FLAG_BLOWOUT_VENTING` is set (instead of matching literal `"bustle_ammo"`).
  - `Sector0AudioEngine.enginePitchScaleForSpec(String specId)` returning `1.0f` for turbine (`m1a2_sepv3_abrams`) and `0.68f` for diesel tanks (`shortcut: reuses pitch-shifted turbine loops until dedicated V-12 diesel / 125mm / 100mm ElevenLabs SFX pack is added`).

- [ ] **Step 1: Write failing JUnit tests in `client/src/test/java/com/sector0/client/MultiVehicleClientTest.java`**

Cover:
- `compactAmmoTag` resolves `3bm60_apfsds` -> `"APFSDS"`, `br412d_aphe` -> `"APHE"`, `3bk29m_heat` -> `"HEAT"`, `3of26_he` -> `"HE"`, `127x108_b32` -> `"12.7"`.
- `resolveBlowoutAnchor` uses custom `blowoutPanel == true` module bone & top-surface coordinates (`[0, 34, 32]` + `halfExtents.y = 4` -> `y = 38.5`), and falls back cleanly when none exists.
- `enginePitchScaleForSpec("m1a2_sepv3_abrams") == 1.0f` vs `enginePitchScaleForSpec("t90m_proryv") < 0.8f`.
- `VehicleInputController` accepts `ammoSlotRequested(3)` when `main_cannon` has 4 `ammoIds`.

- [ ] **Step 2: Run Gradle tests to verify new test fails**

Run: `Set-Location F:\mine_wars\Sector-0\client; .\gradlew.bat test --tests com.sector0.client.MultiVehicleClientTest`
Expected: FAIL (missing new helper methods).

- [ ] **Step 3: Apply the minimal client updates across the 6 files listed above**

Keep every edit narrowly scoped to P0-4, P0-5, P0-7, and 4-slot hotkeys; preserve all existing uncommitted client work.

- [ ] **Step 4: Run full Gradle test suite**

Run: `Set-Location F:\mine_wars\Sector-0\client; .\gradlew.bat test`
Expected: BUILD SUCCESSFUL, all JUnit tests pass.

- [ ] **Step 5: Commit Phase 0 client changes (only the touched Phase 0 files, leaving unrelated working-tree files untouched unless user asks)**

---

### Task 4: Build T-90M «Прорыв» Grey Untextured Model in Blockbench (Milestone 1 Hard Gate)

**Files:**
- Output (working project in Blockbench): `t90m_proryv` (`geckolib_model`, `16 u = 1 m`)

**Interfaces:**
- Produces: approved untextured `t90m_proryv` `geckolib_model` conforming to Section 3 (unified bone tree) and Section 4.1 (dimensions & silhouette) of the spec:
  - Hull: `109.8 × 60.5 × 35.7 u` (`6.86 × 3.78 × 2.23 m`), `hull_body`, `glacis_upper` (Relikt ERA bricks), `glacis_lower`, `engine_deck`, `hull_rear` (left exhaust + fuel drums + slat cage), `skirt_left/right` (hard Relikt panels + soft ERA bags).
  - Running gear: **6 roadwheels per side** (`wheel_l1..6`, `wheel_r1..6`), `idler_left/right`, `sprocket_gear_left/right`, `track_belt_left/right`, bottom at `y = 0`.
  - Turret: `turret` -> `turret_shell`, angled `cheek_left/right` (Relikt wedges), `turret_side_left/right`, `bustle` (rear ammo box + slat cages via `generate_array` with `depth_stagger`), `smoke_left/right` (6+6 Tucha tubes), `gun_mantlet` -> `barrel` (125 mm 2A46M-5 with thermal sleeve & mid-barrel bore evacuator), `commander_sight` (Kalina PK PAN), `rcws_mount` -> `rcws_gun` (12.7 mm Kord UDP).

- [ ] **Step 1: Verify Blockbench MCP connection & gather T-90M references**

Follow `modeling-military-blockbench` + `blockbench-mcp-modeling`: call `get_status`, `find_references` (T-90M Proryv side blueprint, front 3/4, rear 3/4, top), `load_reference` (3–4 clean views), and `zoom_reference` on turret Relikt wedges, rear bustle cage, RCWS Kord, and 6-wheel running gear.

- [ ] **Step 2: Create project & mechanical bone tree**

Call `new_project` (`geckolib_model`, name `t90m_proryv`), then `add_groups` with exact Sector-0 bone names and real articulation pivots (`turret` ring pivot, `gun_mantlet` trunnion pivot, `commander_sight` pivot, `rcws_mount`/`rcws_gun` pivots, `wheel_l1..6`/`wheel_r1..6` axles).

- [ ] **Step 3: Build hull, 6-wheel running gear, turret, Relikt armor, bustle/slats, barrel, optics & RCWS (280–460 cubes)**

Use `add_cubes` (`attach` + `mirror: true`), `add_cylinder` (roadwheels, bore evacuator, barrel, smoke tubes, fuel drums), `generate_array` (`depth_stagger: 0.1` for slat cages & ERA rows). Zero `add_mesh`.

- [ ] **Step 4: Run Milestone 1 quality & clearance gates**

- `compare_reference` on at least 2 angles (side + front 3/4): **`match_percent >= 85%`**.
- `audit_complexity`: not `too_primitive`, 0 `monolithic_box` / `undetailed_slab`.
- `check_model`: 0 `coplanar_overlap`, 0 `duplicate_cube`, 0 `floating_part`, 0 `hidden_cube`, 0 unparented cubes (`fix_z_fighting` if needed).
- `check_sides`: 0 left/right mismatches.
- Articulation clearance test: temporarily rotate `turret` (`±45°`, `±90°`, `180°`) and `gun_mantlet` (`-5°`, `+14°`), inspect with `inspect_model`, verify zero armor clipping, then reset all rotations to `0`.
- `inspect_model` close-ups on turret ring, Relikt cheeks, 6-wheel tracks/skirts, rear bustle slat cage, Kord RCWS, muzzle.

- [ ] **Step 5: Milestone 1 User Review (HARD GATE)**

Call `request_review` on the grey untextured T-90M and confirm camo scheme (Russian 4BO olive-green vs 3-color woodland pixel camo). **Do not proceed to Task 5 until explicit user approval.**

---

### Task 5: T-90M Pixel-Art Texturing, Sector-0 Armor Plugin Markup & Asset Export (Milestone 2)

**Files:**
- Create: `assets/vehicles/t90m_proryv/t90m_proryv.bbmodel`
- Create: `assets/vehicles/t90m_proryv/t90m_proryv.geo.json`
- Create: `assets/vehicles/t90m_proryv/t90m_proryv.png`
- Create: `assets/vehicles/t90m_proryv/t90m_proryv.sector0.json`

**Interfaces:**
- Produces: exported `.geo.json` + `.png` (`1024×1024`) + `.sector0.json` matching Section 4.1 of the spec (passing `validate_vehicle_against_geo` with 0 errors) and `.bbmodel` backup containing `sector0_armor_editor.js` helper cubes/locators (`export: false`).

- [ ] **Step 1: UV pack & pixel-art material/camo texturing**

- `pack_uv` (auto mode) -> `create_texture` (`1024×1024`) -> `apply_texture`.
- `detail_cubes` with `finish: "pixel", blur: 0, noise: 0.03–0.05` (armor green/camo base, dark gunmetal barrel/tracks/RCWS, rubber roadwheel rims, dark soot left exhaust).
- Apply world-space camo script (if multi-color camo approved) + `paint_faces` for Sosna-U/Kalina glass optics, headlight lenses, engine deck grilles, ERA seam highlights.
- Run `check_model` (0 `off_pixel_grid`, 0 `texel_density_mismatch`, 0 untextured faces) + `inspect_model` close-ups.

- [ ] **Step 2: Milestone 2 User Review (HARD GATE)**

Reset to Edit mode (`Timeline.setTime(0)`), call `request_review`. Wait for explicit user approval.

- [ ] **Step 3: Author Sector-0 armor plates, modules, crew & anchors via `sector0_armor_editor.js` and export**

Ensure `tools/blockbench-plugin/sector0_armor_editor.js` is loaded in Blockbench, populate all Section 4.1 armor plates (`hull_ufp_era_relikt`, `hull_glacis_upper`, `hull_glacis_lower`, `turret_cheek_era_left/right`, `turret_cheek_left/right`, `turret_mantlet_armor`, `turret_side_*`, `hull_skirt_era_*`, `hull_rear_slat_*`, `turret_blast_door`, `bustle_blowout_roof`), internal modules (`hull_carousel_ammo` 22 rds `blowout_panel: false`, `bustle_ammo` 10 rds `blowout_panel: true` linked to `turret_blast_door`, 3 crew `driver`/`gunner`/`commander` with NO `loader`, `breech`, `turret_ring`, `turret_drive`, `engine`, `transmission`, `fuel_tank_*`, `left_track`/`right_track`), seats, optics, headlights, weapons (`2a46m5_125mm`, `coax_pktm`, `rcws_kord`), shells (`3bm60_apfsds`, `3bk29m_heat`, `3of26_he`, `762x54r_lps`, `127x108_b32`), smoke launchers, left exhaust, and 6-wheel `tracks_left`/`tracks_right` (with real UV rect of one track link from `t90m_proryv.png`).
Export `.geo.json`, `.png`, `.bbmodel`, and `.sector0.json` into `assets/vehicles/t90m_proryv/`.

---

### Task 6: T-90M Validation, Ballistic & Physics Tests + Live Verification

**Files:**
- Create: `crates/sector0_data/tests/t90m_pack.rs`
- Modify: `crates/sector0_ballistics/tests/war_thunder_ballistics.rs`

- [ ] **Step 1: Write `crates/sector0_data/tests/t90m_pack.rs`**

Assert:
- `parse_geo_json` + `parse_vehicle_spec` succeed and `validate_vehicle_against_geo(&spec, &geo)` returns `Ok(())`.
- `spec.tracks_left.roadwheel_bones.len() == 6` and `tracks_right.roadwheel_bones.len() == 6`.
- Crew module count is `3` (no `ModuleKind::Loader`).
- `hull_carousel_ammo` (`blowout_panel == false`, `ammo_capacity == 22`) and `bustle_ammo` (`blowout_panel == true`, `blast_door_id == Some("turret_blast_door")`, `ammo_capacity == 10`) exist.
- All 3 weapons (`2a46m5_125mm`, `coax_pktm`, `rcws_kord`) and 5 shells validate cleanly.

- [ ] **Step 2: Write T-90M ballistic & physics verification tests in `crates/sector0_ballistics/tests/war_thunder_ballistics.rs`**

Assert:
- `VehicleDamageState::new(&t90m_spec).firepower_factors().reload_time_mult == 1.0`.
- Front turret cheek with active Relikt ERA stops `m830a1` HEAT and consumes 1 `era_charges` on the struck ERA plate.
- Direct APFSDS (`m829a4`) hit through LFP/side into `hull_carousel_ammo` returns `ImpactKind::TurretToss` (`detach_turret == true`).
- Side hit into `bustle_ammo` without breaching `turret_blast_door` returns `ImpactKind::Blowout` (`detach_turret == false`, crew survives).

- [ ] **Step 3: Run full Rust + Java test suites**

Run:
- `Set-Location F:\mine_wars\Sector-0; cargo test --workspace`
- `Set-Location F:\mine_wars\Sector-0\client; .\gradlew.bat test`
Expected: both suites PASS with 0 failures.

- [ ] **Step 4: Commit T-90M pack & tests**

```powershell
git add assets/vehicles/t90m_proryv/ crates/sector0_data/tests/t90m_pack.rs crates/sector0_ballistics/tests/war_thunder_ballistics.rs
git commit -m "feat(vehicles): add T-90M Proryv model, texture, armor spec, and ballistic tests"
```
