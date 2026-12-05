# Sector-0 Milestone 1A (Rust Server, Simulation Crates & Abrams Core) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build and test the complete Rust server foundation, pure simulation crates, M1A2 SEPv3 Abrams asset/armor package, and Blockbench armor-editor plugin for Sector-0 Milestone 1, running on `PfauLabs/mcrs` and ready to pair with the thin Fabric client (Milestone 1B) and future Rust client (Milestone 6).

**Architecture:** Six pure, Bevy-free Rust crates (`sector0_data`, `sector0_protocol`, `sector0_vehicle_physics`, `sector0_ballistics`, `sector0_medical`, `sector0_destruct`) hold 100% of game rules and vehicle math so both the server and the future native Rust client share them directly. `crates/sector0_server` wires those crates as Bevy ECS plugins atop a pinned `PfauLabs/mcrs` dependency without forking `mcrs`, communicating over a versioned `sector0:v1` binary custom-payload channel. The thin Java 25 Fabric client (`client/`) is intentionally split into follow-up Plan 1B (`2026-12-05-m1b-fabric-client-abrams-renderer.md`) once Plan 1A's wire contract and server pass all tests.

**Tech Stack:** Rust (`nightly-2026-09-02`), `PfauLabs/mcrs` (pinned rev `0a84dab7ddbb3b2763d9673f8f84b671002da808`), Bevy ECS (only in `sector0_server`), `glam`, `serde`/`serde_json`, `thiserror`, Blockbench 5.2.2 JS plugin API.

**Spec:** [2026-12-05-sector-0-design.md](../specs/2026-12-05-sector-0-design.md)

## Global Constraints

- Target repository: `f:\mine_wars\Sector-0` (`https://github.com/HRM6996/Sector-0`), commits/PRs merged directly to `main`.
- Pinned `mcrs` dependency: `git = "https://github.com/PfauLabs/mcrs", rev = "0a84dab7ddbb3b2763d9673f8f84b671002da808"` (`26.4-snapshot-7`, protocol `1073742169`, `world_version: 5127`, Rust toolchain `nightly-2026-09-02`). No fork of `mcrs`.
- Simulation crates (`sector0_data`, `sector0_protocol`, `sector0_vehicle_physics`, `sector0_ballistics`, `sector0_medical`, `sector0_destruct`) MUST NOT depend on Bevy, tokio, or `mcrs_minecraft_server` so they compile cleanly for both server and future Rust client.
- Library code never panics on bad input: no `unwrap()`, `expect()`, `panic!()`, or unchecked indexing outside `#[cfg(test)]`.
- Custom protocol channel name: `sector0:v1`, big-endian binary encoding with explicit length caps and `NaN`/non-finite guards.
- Coordinate convention (matching `m1a2_sepv3_abrams` and Blockbench): 16 units = 1 block (1 m), forward `-Z`, right `+X`, up `+Y`, bottom `y = 0`.
- Pixel-art Minecraft aesthetic only (no photorealistic meshes/decals); vanilla survival plugins (e.g., `VanillaMobBrainPlugin`) disabled on the server.

## Review Focus

1. **Glancing armor incidence (`cos(θ) → 0`) & multi-layer ERA/spaced ordering:** a shell grazing a sloped cheek or traversing skirt/ERA → air gap → composite must never produce `NaN`/`inf` thickness, double-hit the same plate, or skip ERA depletion on a second hit. *(Pinned in Task 5)*
2. **M1A2 SEPv3 bustle blowout panel vs. pierced blast door / hull ammo detonation:** hitting bustle ammo with an intact blast door must vent fire upward and burn bustle rounds without tossing the turret or killing crew; hitting hull ammo or penetrating the blast door must trigger catastrophic turret detachment and fatal crew blast. *(Pinned in Task 5)*
3. **Zero/near-zero HP division and repeated hits on already-downed players:** `overkill_ratio = damage / current_hp` must never divide by zero, and a lethal follow-up hit on an already-downed player must transition cleanly to `Dead` rather than re-entering `Downed`. *(Pinned in Task 6)*
4. **Repeated HE impacts on the same `(x, z)` column:** crater depth cap (default `3` blocks) must be enforced relative to the *original* recorded surface Y of that column, not the current floor, so 10 shells in one spot cannot dig to bedrock. *(Pinned in Task 7)*
5. **Malformed, truncated, oversized, or `NaN`-bearing `sector0:v1` packets:** decoding must return `Err(ProtocolError)` without panicking or unbounded allocation, and server input ingestion must reject non-finite vectors without poisoning vehicle transforms. *(Pinned in Tasks 3 and 8)*

---

## File Structure

- `AGENTS.md`, `CLAUDE.md` — repository engineering rules (layer isolation, no panics, pixel-art contract, testing & merge workflow).
- `.gitignore`, `rust-toolchain.toml`, `Cargo.toml` — workspace manifest (`nightly-2026-09-02`, members `crates/*`, shared workspace deps).
- `assets/vehicles/m1a2_sepv3_abrams/` — exported `m1a2_sepv3_abrams.bbmodel`, `m1a2_sepv3_abrams.geo.json`, `m1a2_sepv3_abrams.png`, `m1a2_sepv3_abrams.sector0.json`.
- `tools/blockbench-plugin/sector0_armor_editor.js` — Blockbench 5.2+ plugin to author oriented armor plates, internal modules/crew, and vehicle anchors and export `.sector0.json`.
- `crates/sector0_data/src/{lib.rs,geo.rs,vehicle.rs,armor.rs,ammo.rs,validate.rs}` — `.geo.json` and `.sector0.json` parsers, bone hierarchy resolver, and validation.
- `crates/sector0_protocol/src/{lib.rs,codec.rs,messages.rs,limits.rs}` — `sector0:v1` binary encoder/decoder, bounded sizes, finite-float validation, and golden wire test vectors for Java client parity.
- `crates/sector0_vehicle_physics/src/{lib.rs,suspension.rs,tracks.rs,chassis.rs,turret.rs,heat.rs,detached_turret.rs}` — 7-roadwheel raycast suspension, closed-loop instanced track-link curve solver, chassis/neutral-steer dynamics, WT decoupled turret + 2-axis stabilizer + depression clamp, barrel heat, detached-turret rigid body.
- `crates/sector0_ballistics/src/{lib.rs,projectile.rs,armor_trace.rs,damage.rs,xray.rs}` — external flight, animated bone OBB multi-layer armor raycast, penetration/ricochet/ERA/spalling, module & crew failure + swap timer + fire/FPE, blowout vs turret toss, `XRayHitEvent` builder.
- `crates/sector0_medical/src/{lib.rs,zones.rs,damage.rs}` — Tarkov 7-zone HP, fracture/bleed flags, `overkill_ratio` Downed vs Instant Death, `CorpseRagdollEvent`.
- `crates/sector0_destruct/src/{lib.rs,ramming.rs,explosion.rs,journal.rs}` — ramming momentum vs block strength, capped HE craters against original heightmap, restore journal, pixel-art `BlockDecal` generation.
- `crates/sector0_server/src/{lib.rs,main.rs,net_bridge.rs,vehicle_plugin.rs,ballistics_plugin.rs,destruct_plugin.rs,medical_plugin.rs,proving_ground.rs,commands.rs}` — Bevy ECS server over `mcrs`, `sector0:v1` payload bridge, seated-player override, hybrid crew + `Space` secondary/RCWS + 2nd-player takeover, LRF & smoke state, `/s0` commands, proving ground, and headless E2E tests.

---

### Task 1: Repository Rules, Toolchain, Workspace & Approved Docs Commit

**Files:**
- Create: `AGENTS.md`
- Create: `CLAUDE.md`
- Create: `.gitignore`
- Create: `rust-toolchain.toml`
- Create: `Cargo.toml`
- Existing (commit): `docs/superpowers/specs/2026-12-05-sector-0-design.md`, `docs/superpowers/plans/2026-12-05-m1a-rust-server-and-abrams-core.md`

**Interfaces:**
- Produces: Cargo workspace root (`crates/*`), pinned toolchain `nightly-2026-09-02`, and workspace dependency aliases (`glam`, `serde`, `serde_json`, `thiserror`, `bytes`).

- [ ] **Step 1: Verify local `nightly-2026-09-02` toolchain availability**

Run: `& "$env:USERPROFILE\.cargo\bin\rustup.exe" toolchain list`
If `nightly-2026-09-02` is missing, install it:
`& "$env:USERPROFILE\.cargo\bin\rustup.exe" toolchain install nightly-2026-09-02 --component rustfmt,clippy`
Expected: `nightly-2026-09-02-x86_64-pc-windows-msvc` listed.

- [ ] **Step 2: Create `AGENTS.md`, `CLAUDE.md`, `.gitignore`, `rust-toolchain.toml`, and root `Cargo.toml`**

- `AGENTS.md`: document Sector-0 architecture rules (pure Rust simulation crates with zero Bevy/tokio deps, no `mcrs` fork unless explicitly approved via RFD, no panics in library crates, `sector0:v1` protocol contract, 16 u = 1 m coordinate convention, pixel-art Minecraft aesthetic, TDD + `cargo test --workspace` before every push, PR/merge workflow on `HRM6996/Sector-0`).
- `CLAUDE.md`: short pointer to `AGENTS.md`.
- `.gitignore`: `/target`, `*.lock` kept tracked (do NOT ignore `Cargo.lock`), IDE/OS files, `client/.gradle`, `client/build`, `client/run`, temporary world folders.
- `rust-toolchain.toml`: pin `channel = "nightly-2026-09-02"` with `components = ["rustfmt", "clippy"]`.
- `Cargo.toml`: `[workspace]` with `resolver = "2"`, `members = []` (each crate added in its own task so workspace always compiles cleanly at every commit), `[workspace.package]` (`edition = "2024"`, `license = "MIT OR Apache-2.0"`), and `[workspace.dependencies]` for `glam = "0.30"`, `serde = { version = "1", features = ["derive"] }`, `serde_json = "1"`, `thiserror = "2"`, `bytes = "1"`.

- [ ] **Step 3: Verify Cargo reads the workspace manifest cleanly**

Run: `& "$env:USERPROFILE\.cargo\bin\cargo.exe" metadata --no-deps --format-version 1`
Expected: exits `0` with valid JSON metadata.

- [ ] **Step 4: Commit and push baseline rules, toolchain, spec, and plan to `HRM6996/Sector-0`**

```powershell
git -C f:\mine_wars\Sector-0 add AGENTS.md CLAUDE.md .gitignore rust-toolchain.toml Cargo.toml docs/
git -C f:\mine_wars\Sector-0 commit -m "chore: initialize Sector-0 rules, toolchain, spec, and Milestone 1A plan"
git -C f:\mine_wars\Sector-0 push origin main
```

---

### Task 2: Abrams Asset Export, Blockbench Armor Plugin & `sector0_data` Crate

**Files:**
- Create: `assets/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.bbmodel`
- Create: `assets/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.geo.json`
- Create: `assets/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.png`
- Create: `assets/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.sector0.json`
- Create: `tools/blockbench-plugin/sector0_armor_editor.js`
- Create: `crates/sector0_data/Cargo.toml`
- Create: `crates/sector0_data/src/{lib.rs,geo.rs,vehicle.rs,armor.rs,ammo.rs,validate.rs}`
- Modify: `Cargo.toml` (add `crates/sector0_data` to `members` and `[workspace.dependencies]`)
- Test: `crates/sector0_data/tests/abrams_pack.rs`

**Interfaces:**
- Produces:
  - `sector0_data::geo::{GeoModel, GeoBone, GeoCube, parse_geo_json(&str) -> Result<GeoModel, DataError>}`
  - `sector0_data::armor::{ArmorMaterial, ArmorPlateDef, ModuleKind, ModuleBoxDef}`
  - `sector0_data::ammo::{ShellKind, ShellDef}`
  - `sector0_data::vehicle::{VehicleSpec, SeatRole, SeatDef, TurretDef, OpticDef, HeadlightDef, TrackSideDef, TrackLinkDef, WeaponMountDef, SmokeLauncherDef, parse_vehicle_spec(&str) -> Result<VehicleSpec, DataError>}`
  - `sector0_data::validate::validate_vehicle_against_geo(&VehicleSpec, &GeoModel) -> Result<(), Vec<ValidationError>>`

- [ ] **Step 1: Export `m1a2_sepv3_abrams` from live Blockbench into `assets/vehicles/m1a2_sepv3_abrams/`**

Use Blockbench MCP (`save_project`, `export_project`, `get_texture` / `execute_script` `Blockbench.writeFile`) to export the already-fixed 475-cube `m1a2_sepv3_abrams` into `.bbmodel`, `.geo.json`, and `1024×1024` `.png` inside `f:\mine_wars\Sector-0\assets\vehicles\m1a2_sepv3_abrams\`. Verify all 3 files exist and are non-empty.

- [ ] **Step 2: Create Blockbench plugin `tools/blockbench-plugin/sector0_armor_editor.js`**

Implement a clean standalone Blockbench 5.2+ plugin registering:
- Armor plate metadata on wireframe helper cubes (thickness `mm`, `material`: `rha | composite | era | spaced | structural`, `ke_mult`, `ce_mult`, `era_charges`, `parent_bone`, `blast_door: bool`).
- Internal module/crew boxes (`ammo_rack` with `blowout_panel: bool` & `blast_door_id`, `breech`, `engine`, `transmission`, `fuel_tank`, `turret_ring`, `driver`, `gunner`, `loader`, `commander`, `hp`).
- Anchors: seats (`driver_main`, `rcws_mg`, `gunner_override`, `commander_sight`), optics (zoom levels, `has_flir`, `has_nvg`, `has_lrf`), headlights (pos, dir, cone deg, range), weapon muzzles/casing-eject ports/barrel-heat bones, exhausts, smoke launchers, and track/roadwheel definitions.
- Action **Export Sector-0 Vehicle Spec (`.sector0.json`)** writing JSON matching `VehicleSpec` schema, plus a Node/syntax smoke check (`node --check tools/blockbench-plugin/sector0_armor_editor.js` if `node` exists, or pure JS validation).

- [ ] **Step 3: Author `assets/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.sector0.json`**

Define complete initial M1A2 SEPv3 data aligned to the real exported bone names (`hull`, `turret`, `gun_mantlet`, `barrel`, `commander_sight`, `rcws_mount`, `rcws_gun`, `wheel_l1..7`, `wheel_r1..7`, `idler_left/right`, `sprocket_gear_left/right`, `smoke_left/right`, `headlight_core_left/right`):
- Oriented armor plates: upper/lower glacis, turret cheeks (composite), turret sides, bustle sides/roof, blast door separating `bustle` ammo from crew, hull sides + composite side skirts (`spaced`/`era`), rear engine deck.
- Internal modules & 4 crew (`driver`, `gunner`, `loader`, `commander`), `bustle_ammo` (`blowout_panel: true`, `blast_door_id: "turret_blast_door"`), `hull_ammo` (`blowout_panel: false`).
- Weapons: 120mm M256 (`M829A4` APFSDS, `M830A1` HE/MPAT), coax M240 (`Space` in solo), CROWS M2 .50 cal (`rcws_gun`, `Space` in solo when unmanned or independent on `rcws_mg` seat, with `casing_eject_anchor` and `heat_bone`), plus `TrackSideDef` & `TrackLinkDef` (explicit UV rect on texture for instanced pixel track links).

- [ ] **Step 4: Write failing tests in `crates/sector0_data/tests/abrams_pack.rs`**

```rust
#[test]
fn parses_and_validates_abrams_geo_and_sector0_spec() {
    let geo = parse_geo_json(include_str!("../../../assets/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.geo.json")).unwrap();
    let spec = parse_vehicle_spec(include_str!("../../../assets/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.sector0.json")).unwrap();
    assert!(geo.bones.len() >= 50);
    assert_eq!(spec.tracks_left.roadwheel_bones.len(), 7);
    assert_eq!(spec.tracks_right.roadwheel_bones.len(), 7);
    assert!(validate_vehicle_against_geo(&spec, &geo).is_ok());
}

#[test]
fn rejects_spec_referencing_missing_bone_or_negative_armor() {
    let geo = parse_geo_json(include_str!("../../../assets/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.geo.json")).unwrap();
    let mut spec = parse_vehicle_spec(include_str!("../../../assets/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.sector0.json")).unwrap();
    spec.armor_plates[0].parent_bone = "nonexistent_bone".into();
    spec.armor_plates[0].thickness_mm = -5.0;
    let errs = validate_vehicle_against_geo(&spec, &geo).unwrap_err();
    assert!(errs.len() >= 2);
}
```

- [ ] **Step 5: Run test to verify it fails**

Run: `& "$env:USERPROFILE\.cargo\bin\cargo.exe" test -p sector0_data`
Expected: FAIL (crate/types not implemented yet).

- [ ] **Step 6: Implement `crates/sector0_data`**

Implement clean `serde`-backed structs in `geo.rs`, `armor.rs`, `ammo.rs`, `vehicle.rs`, and strict cross-validation in `validate.rs` (every referenced bone exists in `GeoModel`, all dimensions/thicknesses/ranges finite and `> 0`, unique IDs, valid `blast_door_id` references).

- [ ] **Step 7: Run tests and Clippy to verify pass**

Run: `& "$env:USERPROFILE\.cargo\bin\cargo.exe" test -p sector0_data` and `cargo clippy -p sector0_data -- -D warnings`
Expected: PASS, 0 warnings.

- [ ] **Step 8: Commit**

```powershell
git -C f:\mine_wars\Sector-0 add Cargo.toml assets/ tools/blockbench-plugin/ crates/sector0_data/
git -C f:\mine_wars\Sector-0 commit -m "feat(data): export M1A2 SEPv3 Abrams, add Blockbench armor plugin and sector0_data crate"
```

---

### Task 3: `sector0_protocol` Binary Wire Crate (`sector0:v1`)

**Files:**
- Create: `crates/sector0_protocol/Cargo.toml`
- Create: `crates/sector0_protocol/src/{lib.rs,codec.rs,limits.rs,messages.rs}`
- Modify: `Cargo.toml` (add `crates/sector0_protocol`)
- Test: `crates/sector0_protocol/tests/wire_roundtrip.rs`

**Interfaces:**
- Produces:
  - `pub const CHANNEL: &str = "sector0:v1";`
  - `pub const PROTOCOL_VERSION: u16 = 1;`
  - `pub enum ClientMessage { VehicleInput(VehicleInputMsg), SeatAction(SeatActionMsg), LrfPing(LrfPingMsg), SmokeDeploy, FireExtinguisher }`
  - `pub enum ServerMessage { VehicleSpawn(VehicleSpawnMsg), VehicleDespawn(u32), VehicleState(VehicleStateMsg), ProjectileSpawn(ProjectileSpawnMsg), ProjectileImpact(ProjectileImpactMsg), XRayHit(XRayHitMsg), TurretDetach(TurretDetachMsg), SmokeCloud(SmokeCloudMsg), BlockDecalBatch(BlockDecalBatchMsg), MedicalState(MedicalStateMsg), CorpseRagdoll(CorpseRagdollMsg) }`
  - `pub fn encode_client(&ClientMessage) -> Result<Vec<u8>, ProtocolError>`
  - `pub fn decode_client(&[u8]) -> Result<ClientMessage, ProtocolError>`
  - `pub fn encode_server(&ServerMessage) -> Result<Vec<u8>, ProtocolError>`
  - `pub fn decode_server(&[u8]) -> Result<ServerMessage, ProtocolError>`

- [ ] **Step 1: Write failing round-trip & malformed-input tests in `crates/sector0_protocol/tests/wire_roundtrip.rs`**

Include tests covering:
- Round-trip of every `ClientMessage` and `ServerMessage` variant (`VehicleState` with 7+7 roadwheel compressions, `barrel_heat`, `lrf_distance_m`, flags; `XRayHit` with penetration + spall rays + module status deltas; `BlockDecalBatch`; `MedicalState`; `CorpseRagdoll`), plus a golden-bytes test asserting the exact big-endian header `[0x00, 0x01, discriminant, ...]` for Java codec parity in Plan 1B.
- **Review Focus #5 test:** truncated buffer, unknown discriminant, wrong `PROTOCOL_VERSION`, oversized vector count (`> MAX_DECAL_BATCH` / `> MAX_SPALL_RAYS`), and `f32::NAN` / `f32::INFINITY` in `VehicleInputMsg.aim_world` MUST all return `Err(ProtocolError)` without panicking.

- [ ] **Step 2: Run test to verify it fails**

Run: `& "$env:USERPROFILE\.cargo\bin\cargo.exe" test -p sector0_protocol`
Expected: FAIL.

- [ ] **Step 3: Implement `crates/sector0_protocol`**

Implement deterministic big-endian binary reader/writer (`codec.rs`), explicit collection/string limits (`limits.rs`, total frame `<= 32767` bytes serverbound, `<= 262144` bytes clientbound), strict finite-float checks on decode, and all message types (`messages.rs`).

- [ ] **Step 4: Run tests and Clippy to verify pass**

Run: `& "$env:USERPROFILE\.cargo\bin\cargo.exe" test -p sector0_protocol` and `cargo clippy -p sector0_protocol -- -D warnings`
Expected: PASS, 0 warnings.

- [ ] **Step 5: Commit**

```powershell
git -C f:\mine_wars\Sector-0 add Cargo.toml crates/sector0_protocol/
git -C f:\mine_wars\Sector-0 commit -m "feat(protocol): add versioned sector0:v1 binary codec with bounds and NaN guards"
```

---

### Task 4: `sector0_vehicle_physics` Pure Rust Simulation Crate

**Files:**
- Create: `crates/sector0_vehicle_physics/Cargo.toml`
- Create: `crates/sector0_vehicle_physics/src/{lib.rs,suspension.rs,tracks.rs,chassis.rs,turret.rs,heat.rs,detached_turret.rs}`
- Modify: `Cargo.toml` (add `crates/sector0_vehicle_physics`)
- Test: `crates/sector0_vehicle_physics/tests/abrams_physics.rs`

**Interfaces:**
- Consumes: `sector0_data::vehicle::{VehicleSpec, TurretDef, TrackSideDef}`
- Produces:
  - `pub trait VoxelSolidQuery { fn surface_height_below(&self, x: f64, y_start: f64, z: f64, max_drop: f64) -> Option<f64>; fn is_solid(&self, bx: i32, by: i32, bz: i32) -> bool; }`
  - `pub struct VehicleChassisState` (world pos `DVec3`, velocity `DVec3`, yaw/pitch/roll `f32`, angular vel, gear `i8`, rpm `f32`, `left_wheel_offsets: Vec<f32>`, `right_wheel_offsets: Vec<f32>`, `left_track_distance: f32`, `right_track_distance: f32`, `left_slip: f32`, `right_slip: f32`)
  - `pub fn step_chassis(state: &mut VehicleChassisState, input: &DriveInput, spec: &VehicleSpec, world: &impl VoxelSolidQuery, dt: f32, substeps: u8, mobility: MobilityModifiers)`
  - `pub struct TrackLinkPose { pub local_pos: glam::Vec3, pub pitch_rad: f32 }`
  - `pub fn solve_track_links(side: &TrackSideDef, wheel_offsets: &[f32], travel_distance: f32) -> Vec<TrackLinkPose>`
  - `pub struct TurretState { pub yaw_rad: f32, pub pitch_rad: f32, pub rcws_yaw_rad: f32, pub rcws_pitch_rad: f32 }`
  - `pub fn step_turret(turret: &mut TurretState, chassis_rot: glam::Quat, chassis_pos: glam::DVec3, desired_aim: glam::DVec3, def: &TurretDef, dt: f32, stabilizer_on: bool, traverse_mult: f32)`
  - `pub struct BarrelHeatState { pub heat: f32, pub overheated: bool }` + `step_heat` / `add_shot_heat`
  - `pub struct DetachedTurretState` + `spawn_detached_turret` + `step_detached_turret`

- [ ] **Step 1: Write failing tests in `crates/sector0_vehicle_physics/tests/abrams_physics.rs`**

Tests using an analytical test `VoxelSolidQuery` (flat ground + 1-block step + ramp):
1. **Suspension on a step:** driving the Abrams front wheels onto a 1-block bump compresses front roadwheels (`wheel_l1/l2`, `wheel_r1/r2`) more than rear wheels and tilts chassis pitch upward smoothly without exploding (`pitch.is_finite()`, bounded).
2. **Conforming track links:** `solve_track_links` returns a closed loop of link poses whose bottom links follow individual compressed wheel Y positions and shift forward smoothly when `travel_distance` increases.
3. **Neutral steer:** turning in place (`throttle = 0, steer = 1`) spins left/right tracks in opposite directions and rotates yaw cleanly.
4. **WT decoupled turret + 2-axis stabilizer + engine-deck clamp:** rotating turret toward a target respects `max_traverse_deg_per_sec`, holds world aim pitch steady when chassis pitches ±8° with `stabilizer_on = true`, and clamps barrel depression upward over the rear `engine_deck` arc.
5. **Barrel heat & detached turret:** sustained firing drives `heat` to `1.0` (`overheated = true`) and cools smoothly; detached turret launches upward, tumbles, and comes to rest on ground (`y >= ground_y`).

- [ ] **Step 2: Run test to verify it fails**

Run: `& "$env:USERPROFILE\.cargo\bin\cargo.exe" test -p sector0_vehicle_physics`
Expected: FAIL.

- [ ] **Step 3: Implement `crates/sector0_vehicle_physics`**

Implement spring-damper raycast suspension (`suspension.rs`), closed-loop track polyline + equal-arc-length instanced link placement (`tracks.rs`), tank drivetrain + neutral-steer + lateral friction (`chassis.rs`), decoupled world-aim solver + 2-axis stabilizer + rear deck depression limit (`turret.rs`), barrel heat (`heat.rs`), and detached turret rigid-body kinematics (`detached_turret.rs`).

- [ ] **Step 4: Run tests and Clippy to verify pass**

Run: `& "$env:USERPROFILE\.cargo\bin\cargo.exe" test -p sector0_vehicle_physics` and `cargo clippy -p sector0_vehicle_physics -- -D warnings`
Expected: PASS, 0 warnings.

- [ ] **Step 5: Commit**

```powershell
git -C f:\mine_wars\Sector-0 add Cargo.toml crates/sector0_vehicle_physics/
git -C f:\mine_wars\Sector-0 commit -m "feat(physics): add 7-wheel suspension, conforming track solver, WT turret, heat and turret toss"
```

---

### Task 5: `sector0_ballistics` Pure Rust Armor, Pen/Ricochet, Spalling, Blowout & X-Ray Crate

**Files:**
- Create: `crates/sector0_ballistics/Cargo.toml`
- Create: `crates/sector0_ballistics/src/{lib.rs,projectile.rs,armor_trace.rs,damage.rs,xray.rs}`
- Modify: `Cargo.toml` (add `crates/sector0_ballistics`)
- Test: `crates/sector0_ballistics/tests/war_thunder_ballistics.rs`

**Interfaces:**
- Consumes: `sector0_data::{armor::*, ammo::*, vehicle::VehicleSpec}`, `sector0_protocol::messages::XRayHitMsg`
- Produces:
  - `pub struct VehicleDamageState` (plate ERA remaining charges, module HPs/states, crew HPs/alive, `crew_swap_timer_s: Option<f32>`, `fuel_fire_active: bool`, `fpe_charges: u8`, `blowout_venting_s: f32`, `bustle_ammo_count: u16`, `hull_ammo_count: u16`, `knocked_out: bool`, `turret_detached: bool`)
  - `pub struct BoneWorldTransforms` (map of bone name → world `Mat4` for live hull/turret/mantlet pose)
  - `pub struct BallisticHitOutcome { pub kind: ImpactKind, pub ricochet_vel: Option<glam::DVec3>, pub xray: XRayHitMsg, pub detach_turret: bool, pub blowout_triggered: bool, pub crew_blast_damage: f32, pub knocked_out_now: bool }`
  - `pub fn resolve_vehicle_hit(spec: &VehicleSpec, damage: &mut VehicleDamageState, bones: &BoneWorldTransforms, shell: &ShellDef, ray_origin: glam::DVec3, ray_dir: glam::DVec3, impact_speed_mps: f32, rng_seed: u64) -> Option<BallisticHitOutcome>`
  - `pub fn step_damage_timers(damage: &mut VehicleDamageState, dt: f32) -> DamageTickEvents` (handles crew-swap completion, fire DoT, blowout fire venting countdown)
  - `pub fn trigger_fpe(damage: &mut VehicleDamageState) -> bool`
  - `pub fn step_projectile(proj: &mut ProjectileState, dt: f32)`

- [ ] **Step 1: Write failing tests in `crates/sector0_ballistics/tests/war_thunder_ballistics.rs`**

Load the real `m1a2_sepv3_abrams.sector0.json` and assert:
1. **Review Focus #1 (Glancing angle & multi-layer ERA):** firing an APFSDS at `87°` off normal ricochets cleanly (`ImpactKind::Ricochet`, finite `ricochet_vel`, no `NaN`); firing HEAT through an ERA side skirt depletes that ERA tile's charge and stops short of the hull, while a second HEAT shot into the *same* depleted tile penetrates the hull.
2. **Effective thickness & normalization:** APFSDS penetrates thin rear/side hull and generates spall rays hitting engine/fuel/crew, while failing to penetrate thick front turret cheek composite at oblique angle.
3. **Review Focus #2 (Abrams blowout panel vs. hull ammo detonation):**
   - Side shot penetrating `bustle` into `bustle_ammo` (with `turret_blast_door` intact) triggers `blowout_triggered == true`, `detach_turret == false`, drains `bustle_ammo_count` to `0`, and keeps crew alive.
   - Shot hitting `hull_ammo` (or penetrating `turret_blast_door` into `bustle_ammo`) triggers `detach_turret == true`, `knocked_out_now == true`, and high `crew_blast_damage`.
4. **Module failures, crew swap & fire/FPE:** killing `gunner` starts `crew_swap_timer_s`, which resolves after countdown when `loader` or `commander` is alive; knocking out crew below 2 surviving marks `knocked_out == true`; igniting `fuel_tank` applies fire DoT until `trigger_fpe` extinguishes it.
5. **X-ray hitcam data:** penetrating hit populates `XRayHitMsg` with entry point, internal path, spall rays, and damaged module/crew IDs.

- [ ] **Step 2: Run test to verify it fails**

Run: `& "$env:USERPROFILE\.cargo\bin\cargo.exe" test -p sector0_ballistics`
Expected: FAIL.

- [ ] **Step 3: Implement `crates/sector0_ballistics`**

Implement ballistic flight (`projectile.rs`), sorted sequential OBB layer raycasting in bone-local space with `cos_theta.max(0.05)` clamp and ricochet probability/threshold tables per `ShellKind` (`armor_trace.rs`), spalling cone + internal module/crew intersection + Abrams blowout/blast-door logic + crew-swap/fire timers (`damage.rs`), and `XRayHitMsg` assembly (`xray.rs`).

- [ ] **Step 4: Run tests and Clippy to verify pass**

Run: `& "$env:USERPROFILE\.cargo\bin\cargo.exe" test -p sector0_ballistics` and `cargo clippy -p sector0_ballistics -- -D warnings`
Expected: PASS, 0 warnings.

- [ ] **Step 5: Commit**

```powershell
git -C f:\mine_wars\Sector-0 add Cargo.toml crates/sector0_ballistics/
git -C f:\mine_wars\Sector-0 commit -m "feat(ballistics): add multi-layer armor, ricochets, spalling, blowout panels and X-ray events"
```

---

### Task 6: `sector0_medical` Pure Rust Tarkov 7-Zone Health, Knockdown & Ragdoll Crate

**Files:**
- Create: `crates/sector0_medical/Cargo.toml`
- Create: `crates/sector0_medical/src/{lib.rs,zones.rs,damage.rs}`
- Modify: `Cargo.toml` (add `crates/sector0_medical`)
- Test: `crates/sector0_medical/tests/tarkov_medical.rs`

**Interfaces:**
- Produces:
  - `pub enum BodyZone { Head, Thorax, Stomach, LeftArm, RightArm, LeftLeg, RightLeg }`
  - `pub enum LifeState { Alive, Downed { bleedout_s: f32 }, Dead }`
  - `pub enum DismembermentKind { IntactRagdoll, ZoneDestroyed(BodyZone), FullBlastScatter }`
  - `pub struct PlayerMedicalState` (per-zone HP/max HP, fractured/bleeding flags, `life_state: LifeState`, movement speed multiplier, aim sway multiplier)
  - `pub struct MedicalDamageOutcome { pub life_state: LifeState, pub ragdoll: Option<DismembermentKind>, pub spawn_blood_pool: bool }`
  - `pub fn apply_zone_damage(state: &mut PlayerMedicalState, zone: BodyZone, damage: f32, is_explosive: bool) -> MedicalDamageOutcome`
  - `pub fn step_medical(state: &mut PlayerMedicalState, dt: f32) -> Option<DismembermentKind>`

- [ ] **Step 1: Write failing tests in `crates/sector0_medical/tests/tarkov_medical.rs`**

1. **Leg fracture/blackout:** shooting `LeftLeg` to `0` drops `movement_speed_mult` sharply (`<= 0.45`) and keeps player `Alive`.
2. **Moderate overkill → Knockdown (`Downed`):** finishing low HP with a small pistol shot (`damage` modest vs `current_hp`) transitions `Alive` → `Downed`, NOT `Dead`.
3. **Extreme overkill → Instant Death + localized dismemberment:** heavy tank shell to `Head` at `80%` HP (`overkill_ratio` above threshold) transitions directly to `Dead` with `DismembermentKind::ZoneDestroyed(BodyZone::Head)` and `spawn_blood_pool == true`; massive bomb/HE explosion yields `DismembermentKind::FullBlastScatter`.
4. **Review Focus #3 (Zero HP guard & already-downed follow-up):** calling `apply_zone_damage` when zone HP is already `0.0` never divides by zero (`!NaN`), and lethal follow-up damage on a `Downed` player transitions cleanly to `Dead`.

- [ ] **Step 2: Run test to verify it fails**

Run: `& "$env:USERPROFILE\.cargo\bin\cargo.exe" test -p sector0_medical`
Expected: FAIL.

- [ ] **Step 3: Implement `crates/sector0_medical`**

Implement 7-zone health defaults (Tarkov-inspired: Head 35, Thorax 85, Stomach 70, Arms 60 each, Legs 65 each), fracture/bleed propagation, safe `overkill_ratio = damage / current_hp.max(1.0)` thresholds (`>= 2.5` instant death, `>= 4.0` zone destruction, explosive `>= 3.0` full scatter), and downed bleed-out ticking.

- [ ] **Step 4: Run tests and Clippy to verify pass**

Run: `& "$env:USERPROFILE\.cargo\bin\cargo.exe" test -p sector0_medical` and `cargo clippy -p sector0_medical -- -D warnings`
Expected: PASS, 0 warnings.

- [ ] **Step 5: Commit**

```powershell
git -C f:\mine_wars\Sector-0 add Cargo.toml crates/sector0_medical/
git -C f:\mine_wars\Sector-0 commit -m "feat(medical): add Tarkov 7-zone health, overkill knockdown vs instant death and ragdoll outcomes"
```

---

### Task 7: `sector0_destruct` Pure Rust Voxel Ramming, Capped HE Craters, Restore Journal & Decals Crate

**Files:**
- Create: `crates/sector0_destruct/Cargo.toml`
- Create: `crates/sector0_destruct/src/{lib.rs,ramming.rs,explosion.rs,journal.rs}`
- Modify: `Cargo.toml` (add `crates/sector0_destruct`)
- Test: `crates/sector0_destruct/tests/destruct_kernel.rs`

**Interfaces:**
- Produces:
  - `pub enum BlockStrengthClass { Air, Fragile, WoodFence, BrickWall, ReinforcedConcrete, Indestructible }`
  - `pub enum DecalKind { BlastScorch, ShrapnelChips, TrackRut, BloodPool }`
  - `pub struct BlockDecal { pub pos: [i32; 3], pub face: u8, pub kind: DecalKind }`
  - `pub trait DestructWorldQuery { fn strength(&self, pos: [i32; 3]) -> BlockStrengthClass; fn raw_state_id(&self, pos: [i32; 3]) -> u32; }`
  - `pub struct SectorRestoreJournal` (tracks `original_surface_y: HashMap<(i32, i32), i32>` and first-touch original block state per `[i32; 3]`, plus `drain_restore_batch(max_blocks: usize) -> Vec<([i32; 3], u32)>`)
  - `pub struct DestructionResult { pub broken_blocks: Vec<[i32; 3]>, pub decals: Vec<BlockDecal>, pub speed_loss_mps: f32 }`
  - `pub fn resolve_ramming(world: &impl DestructWorldQuery, journal: &mut SectorRestoreJournal, mass_tons: f32, speed_mps: f32, swept_blocks: &[[i32; 3]]) -> DestructionResult`
  - `pub fn resolve_he_explosion(world: &impl DestructWorldQuery, journal: &mut SectorRestoreJournal, center: [f64; 3], blast_power: f32, max_crater_depth: i32) -> DestructionResult`

- [ ] **Step 1: Write failing tests in `crates/sector0_destruct/tests/destruct_kernel.rs`**

1. **Ramming fences vs walls:** slow 66-ton tank crushes `WoodFence` effortlessly; fast tank breaks `BrickWall` with measurable `speed_loss_mps`; slow tank (`2 m/s`) is stopped by `BrickWall` without breaking it.
2. **Review Focus #4 (Repeated HE blasts respect original surface heightmap depth cap):** firing 5 consecutive HE explosions at the exact same `(0, 64, 0)` coordinates with `max_crater_depth = 3` never breaks any block below `y = 61`, and `journal` records only the original pre-crater block states.
3. **Decals & sector restore:** surviving blocks bordering the crater receive `BlastScorch`/`ShrapnelChips` decals on exposed faces, and `journal.drain_restore_batch(usize::MAX)` restores every broken block to its original state.

- [ ] **Step 2: Run test to verify it fails**

Run: `& "$env:USERPROFILE\.cargo\bin\cargo.exe" test -p sector0_destruct`
Expected: FAIL.

- [ ] **Step 3: Implement `crates/sector0_destruct`**

Implement momentum/energy ramming classifier (`ramming.rs`), spherical/raycast HE crater solver honoring `original_surface_y - max_crater_depth` and exposed-neighbor decal emission (`explosion.rs`), and first-write-wins restore journal (`journal.rs`).

- [ ] **Step 4: Run tests and Clippy to verify pass**

Run: `& "$env:USERPROFILE\.cargo\bin\cargo.exe" test -p sector0_destruct` and `cargo clippy -p sector0_destruct -- -D warnings`
Expected: PASS, 0 warnings.

- [ ] **Step 5: Commit**

```powershell
git -C f:\mine_wars\Sector-0 add Cargo.toml crates/sector0_destruct/
git -C f:\mine_wars\Sector-0 commit -m "feat(destruct): add ramming, depth-capped HE craters, restore journal and block decals"
```

---

### Task 8: `sector0_server` Runnable `mcrs` Bevy ECS Server, Proving Ground & E2E Tests

**Files:**
- Create: `crates/sector0_server/Cargo.toml`
- Create: `crates/sector0_server/src/{lib.rs,main.rs,net_bridge.rs,vehicle_plugin.rs,ballistics_plugin.rs,destruct_plugin.rs,medical_plugin.rs,proving_ground.rs,commands.rs}`
- Modify: `Cargo.toml` (add `crates/sector0_server`, set `default-members = ["crates/sector0_server"]`, add pinned `mcrs` workspace git dependencies at rev `0a84dab7ddbb3b2763d9673f8f84b671002da808`)
- Test: `crates/sector0_server/tests/proving_ground_e2e.rs`

**Interfaces:**
- Consumes: all 6 `sector0_*` crates + `mcrs_minecraft_server`, `mcrs_minecraft_engine_shared`, `mcrs_minecraft_engine_world`, `mcrs_minecraft_engine_player`, `mcrs_minecraft_protocol`, `mcrs_minecraft_protocol_game`, `mcrs_minecraft_command_engine`.
- Produces:
  - `Sector0ServerPlugin` (adds `Sector0NetBridgePlugin`, `Sector0VehiclePlugin`, `Sector0BallisticsPlugin`, `Sector0DestructPlugin`, `Sector0MedicalPlugin`, `Sector0ProvingGroundPlugin`, `Sector0CommandsPlugin`)
  - Runnable binary `sector0_server` (`cargo run --release -p sector0_server`) with `VanillaMobBrainPlugin` disabled, flat proving ground (bumps, ramps, fences, brick walls, target Abrams), and `/s0` commands (`spawn`, `target`, `ammo`, `reset`, `hit`, `repair`).

- [ ] **Step 1: Add pinned `mcrs` git dependencies & `crates/sector0_server/Cargo.toml` and verify dependency resolution**

Pin all `mcrs_*` crates to `git = "https://github.com/PfauLabs/mcrs", rev = "0a84dab7ddbb3b2763d9673f8f84b671002da808"`. Run `cargo check -p sector0_server` (after minimal stub `lib.rs`/`main.rs`) to verify Cargo resolves and compiles `mcrs` on `nightly-2026-09-02` cleanly on Windows.

- [ ] **Step 2: Write failing integration tests in `crates/sector0_server/tests/proving_ground_e2e.rs`**

Headless Bevy ECS integration tests exercising the full server pipeline:
1. **Payload bridge & invalid input guard (Review Focus #5):** injecting a `sector0:v1` `VehicleInput` with valid throttle moves the spawned Abrams forward and emits an encoded `ClientboundCustomPayload` `VehicleState` onto `OutboundPlayerPacket`; injecting a `NaN` aim vector is rejected safely without poisoning `Transform`.
2. **Hybrid crew & 2nd-player RCWS takeover:** solo `driver_main` pressing secondary fire (`Space`) fires coax/RCWS and increments `barrel_heat`; when a 2nd player occupies `rcws_mg`, `rcws_yaw/pitch` tracks Player 2's aim while `driver_main` keeps main turret control.
3. **End-to-end Abrams vs target Abrams combat + destruction:** firing APFSDS into target bustle triggers blowout venting without turret toss; firing APFSDS into target hull ammo triggers `TurretDetach`, emits `XRayHit` + `CorpseRagdoll` / `MedicalState` for occupants; firing HE at the brick wall emits `BlockSetRequest` edits (capped depth) + `BlockDecalBatch` and `/s0 reset` restores blocks from `SectorRestoreJournal`.

- [ ] **Step 3: Run test to verify it fails**

Run: `& "$env:USERPROFILE\.cargo\bin\cargo.exe" test -p sector0_server`
Expected: FAIL.

- [ ] **Step 4: Implement `crates/sector0_server`**

- `net_bridge.rs`: observer on `On<Received<ServerboundCustomPayload<'static>>>` filtering channel `sector0:v1` → decodes `ClientMessage` → dispatches Bevy events; helper `send_sector0_message(...)` encoding `ServerMessage` inside raw `ClientboundCustomPayload` frame using `row_of(..., "custom_payload")` + `OutboundPlayerPacket` (`PacketPayload::OwnEntityState` / `PacketPayload::Replication`).
- `vehicle_plugin.rs`: loads `assets/vehicles/m1a2_sepv3_abrams/` at startup; simulates all spawned vehicles in `FixedUpdate` via `sector0_vehicle_physics` querying `WorldView` (`BlockVolume`); clamps seated/downed player `Transform` to seat/crawl state after `process_movement` so vanilla foot validation never rubber-bands occupants; tracks LRF raycast and `SmokeCloud` volumes.
- `ballistics_plugin.rs` & `destruct_plugin.rs` & `medical_plugin.rs`: steps live projectiles against `WorldView` + vehicle animated bone OBBs, applies `sector0_ballistics`, `sector0_destruct` (`BlockSetRequest` + `BlockDecalBatch`), and `sector0_medical` (`MedicalState` + `CorpseRagdoll`), broadcasting updates on `sector0:v1`.
- `proving_ground.rs` & `commands.rs`: spawns proving-ground terrain features (bumps/ramps for 7-wheel suspension tests, fences, brick walls, static target Abrams) and registers `/s0` commands via `AppCommandsExt`.
- `main.rs`: boots `MinecraftServerPlugins` with `.disable::<VanillaMobBrainPlugin>()` + `Sector0ServerPlugin` (respecting `MCRS_*` env vars like stock `mcrs`).

- [ ] **Step 5: Run full workspace tests, Clippy, and release check**

Run:
- `& "$env:USERPROFILE\.cargo\bin\cargo.exe" test --workspace`
- `& "$env:USERPROFILE\.cargo\bin\cargo.exe" clippy --workspace -- -D warnings`
Expected: ALL tests PASS across all 7 crates, 0 warnings.

- [ ] **Step 6: Commit and merge cleanly into `HRM6996/Sector-0` `main`**

```powershell
git -C f:\mine_wars\Sector-0 add Cargo.toml Cargo.lock crates/sector0_server/
git -C f:\mine_wars\Sector-0 commit -m "feat(server): add mcrs-based Sector-0 server, sector0:v1 bridge, Abrams proving ground and E2E tests"
git -C f:\mine_wars\Sector-0 push origin main
```

---

## Follow-Up Plan (Next After Plan 1A Passes)

- **Plan 1B (`docs/superpowers/plans/2026-12-05-m1b-fabric-client-abrams-renderer.md`):** Thin Java 25 Fabric client mod (`client/`, `26.4-snapshot-7`) implementing the `sector0:v1` codec mirror against Plan 1A's golden wire vectors, procedural `.geo.json` + instanced pixel track-link renderer, WT decoupled dual reticle + 1st-person gunner/RCWS optics (zoom/FLIR/NVG/LRF), tactical HUD, forward dynamic headlights, glowing overheated barrels + 3D ejected casings, track mud/dust/exhaust/smoke VFX, X-ray hitcam HUD, detached tumbling turret, pixel block decals, knockdown crawl & pixel ragdoll/dismemberment.
