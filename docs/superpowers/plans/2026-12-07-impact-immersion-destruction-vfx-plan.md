# Impact Immersion, Destruction, VFX, Lighting & Camera Overhaul Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Overhaul shell impacts, craters, ricochets, dynamic detonation flashes, localized screen glare, and two-stage camera shake in Sector-0 to match real proving-ground ordnance physics in a cohesive semi-pixelated Minecraft aesthetic while preserving 20 TPS and smooth FPS under MLRS salvos.

**Architecture:** Extend `sector0:v1` (`0x05 ProjectileImpact` and `0x0F VehicleHitDecal`) in Rust ↔ Java lockstep with impact velocity direction, caliber, external detonation TNT yield, and shell style. Upgrade pure-sim `sector0_destruct` for `R_exc`/`R_crater`-anchored asymmetric craters, rim noise, bedrock cushioning, surface block conversion, and sparse decals; upgrade client `DecalTextureAtlas`, `MuzzleBlastPool`, `Sector0ParticleEmitter`, `Sector0VfxRenderer`, `Sector0WorldRenderer`, `Sector0ShaderBridge`, `ConcussionController`, `s0_concussion.fsh`, `BlastWaveScheduler`, `CameraShakeController`, and `CameraMixin` with adaptive salvo LOD and zero new shader passes or UBO growth.

**Tech Stack:** Rust (`nightly-2026-09-02`, Bevy ECS, `glam`, `mcrs`), Java 21+ / Fabric MC `26.4-snapshot-7` (`JOML`, JUnit 5, GLSL 330 `PostPass`).

**Spec:** [docs/superpowers/specs/2026-12-07-impact-immersion-destruction-vfx-design.md](file:///F:/mine_wars/Sector-0/docs/superpowers/specs/2026-12-07-impact-immersion-destruction-vfx-design.md)

---

## Global Constraints

- **Pure simulation crate isolation:** `sector0_destruct`, `sector0_ballistics`, and `sector0_protocol` MUST NOT depend on `bevy`, `tokio`, or `mcrs_minecraft_server`; no `unwrap()`, `expect()`, `panic!()`, or unchecked indexing outside `#[cfg(test)]`; guard all floats with `is_finite()`.
- **No `mcrs` fork and no new external dependencies.**
- **Rust ↔ Java wire parity (`sector0:v1`):** `crates/sector0_protocol/src/{messages,codec}.rs` and `client/.../protocol/{Sector0Messages,Sector0Codec}.java` MUST stay strictly big-endian byte-identical with finite-float validation and tag bounds.
- **Semi-pixelated Minecraft-hybrid aesthetic:** All new/updated procedural sprites in `DecalTextureAtlas` use `32×32` px tiles, `FilterMode.NEAREST`, and 6–9 stepped alpha/tone levels (no photorealistic linear blur, no chunky 8-bit blocks).
- **Shader & UBO invariant:** `Sector0ShaderData` stays `57 * vec4` (`912` bytes `std140`); 0 new GLSL post-passes; always yield cleanly to FLIR, NVG, and Iris/Oculus.
- **No floating decals or debris:** Armor decals project strictly onto non-deco `.geo.json` faces within rotated plate bounds; `DirtClod`, `CraterSmolder`, `TrackMark`, `BloodDecal`, and `BlockDecal` respect live voxel support.
- **Enclosed armor immunity:** `seat.is_enclosed == true` keeps `0.0` concussion intensity, `0.0` tinnitus, `1.0` world audio gain, `0.25×` blast trauma ratio, and `0.0` visual glare in 3rd-person (`<= 0.22` localized glare only in 1st-person day optics).
- **Sector restore parity:** Every broken OR surface-replaced crater block records its original pre-battle `raw_state_id` in `SectorRestoreJournal` on first touch.
- **Git hygiene:** Work on a dedicated feature branch (created via `using-git-worktrees` or feature branch off `main`); check `git status --short` before every commit and stage ONLY task files (never `git add -A`).

## Review Focus

1. **1-block-thin soil directly over bedrock:** Bedrock cushion must NOT block excavating a top surface block when nothing above it was broken, and must never overwrite `Indestructible` bedrock itself. *(Pinned in Task 2)*
2. **Overlapping craters & sector restore:** A second blast hitting blocks already converted to `mud`/`coarse_dirt` must preserve the first-touch original `grass_block` state in `SectorRestoreJournal` so restore returns the exact initial terrain. *(Pinned in Task 2)*
3. **Degenerate / zero / normal-parallel impact directions:** `in_dir = [0, 0, 0]` or `local_dir` parallel to `local_normal` (e.g., turret cookoff or perpendicular hit) must never produce `NaN` rotation angles, invisible decals, or zero-length spark cones. *(Pinned in Task 4 & Task 5)*
4. **40-rocket BM-21 Grad salvo stress:** Rapid 40-impact bursts must keep `MuzzleBlastPool` strictly within caps via adaptive LOD while preserving flashes and tall smoke plumes, and keeping enclosed 3P glare/concussion at `0.0`. *(Pinned in Task 5 & Task 6)*
5. **Behind-camera / off-axis glare projection:** A blast behind the camera (`clip.w <= 0` or `dot(camFwd, toBlast) <= -0.15`) must NEVER project inverted onto the front screen, and active FLIR/NVG must suppress glare completely. *(Pinned in Task 6)*

---

## File Structure

| Area | Files | Responsibility |
|---|---|---|
| Protocol & Ballistics | `crates/sector0_ballistics/src/damage.rs`, `crates/sector0_protocol/src/{messages,codec}.rs`, `client/.../protocol/{Sector0Messages,Sector0Codec}.java`, `crates/sector0_server/src/{ballistics_plugin,vehicle_plugin}.rs` | Carry `in_dir`, `caliber_mm`, external detonation `tnt_eq_kg` on `0x05`; carry bone-local `local_dir`, `shell_style` on `0x0F`. |
| Crater & Terrain Sim | `crates/sector0_destruct/src/{lib,explosion}.rs`, `crates/sector0_server/src/destruct_plugin.rs` | `R_exc`/`R_crater` anisotropic noisy craters, bedrock cushion, surface block replacement + journal rollback, sparse decals. |
| Pixel Atlases & World Decals | `client/.../vfx/DecalTextureAtlas.java`, `client/.../vfx/Sector0VfxRenderer.java` | `128×128` `NEAREST` 32px atlases (`decal_atlas`, `armor_damage_atlas`, `vfx_sprite_atlas`), seamless rotated block decals, render distance culling. |
| Armor Decals | `client/.../render/Sector0WorldRenderer.java` | Trajectory-aligned rotated-AABB-clamped ricochet gouges, 3-variant style selection, brief heavy-ricochet hot-scrape glow. |
| Multi-Phase VFX & Pools | `client/.../vfx/MuzzleBlastPool.java`, `client/.../vfx/Sector0ParticleEmitter.java`, `client/.../audio/Sector0AudioEngine.java` | `BlastFlash`, `CraterSmolder`, 8 `SpriteKind`s, adaptive salvo/distance LOD, 4-phase terrain & armor-surface detonations, kinetic dirt geyser, directional ricochet spray, audio fallback. |
| Lighting & Localized Glare | `client/.../vfx/ConcussionController.java`, `client/.../render/Sector0ShaderBridge.java`, `client/.../render/Sector0WorldRenderer.java`, `client/.../shaders/post/s0_concussion.fsh` | High-priority `BlastFlash` dynamic point lights, `Params2.w` packed screen-space UV glare `[-0.5, 1.5]²`, directional radial glare in GLSL (works at `ShaderTier.OFF`). |
| Two-Stage Camera Shake | `client/.../vfx/BlastWaveScheduler.java`, `client/.../input/CameraShakeController.java`, `client/.../mixin/CameraMixin.java` | `1600 m/s` seismic ground shock + `343 m/s` underdamped spring air-blast rebound, `0.42×` enclosed hull kick (`0.25×` trauma preserved), short FOV micro-punch. |

---

### Task 1: Wire Protocol Lockstep (`0x05`, `0x0F`) & External Detonation Contract

**Files:**
- Modify: `crates/sector0_ballistics/src/damage.rs:618-634,934-994,1377-1434`
- Modify: `crates/sector0_protocol/src/messages.rs:498-505,634-644`
- Modify: `crates/sector0_protocol/src/codec.rs:331-341,419-427,561-567,616-623`
- Modify: `crates/sector0_server/src/ballistics_plugin.rs:1410-2100`
- Modify: `crates/sector0_server/src/vehicle_plugin.rs:6158-6170`
- Modify: `client/src/main/java/com/sector0/client/protocol/Sector0Messages.java:1049-1065,1436-1455`
- Modify: `client/src/main/java/com/sector0/client/protocol/Sector0Codec.java:305-312,373-381,484-490,537-544`
- Test: `crates/sector0_protocol/tests/wire_roundtrip.rs`, `crates/sector0_server/src/ballistics_plugin.rs` (`mod tests`), `client/src/test/java/com/sector0/client/protocol/Sector0CodecTest.java`, `client/src/test/java/com/sector0/client/state/ClientWorldStateTest.java`, `client/src/test/java/com/sector0/client/input/VehicleCollisionAndShakeTest.java`, `client/src/test/java/com/sector0/client/vfx/VfxPoolsTest.java`

**Interfaces:**
- Produces (Rust):
  - `BallisticHitOutcome::hit_local_dir: [f32; 3]`
  - `pub const SHELL_STYLE_KINETIC_AP: u8 = 0; pub const SHELL_STYLE_HEAT: u8 = 1; pub const SHELL_STYLE_HE_BLAST: u8 = 2; pub const SHELL_STYLE_AUTOCANNON_BULLET: u8 = 3;`
  - `ProjectileImpactMsg { projectile_id: u32, pos: [f64; 3], normal: [f32; 3], kind: ImpactKind, hit_vehicle_id: Option<u32>, in_dir: [f32; 3], caliber_mm: f32, tnt_eq_kg: f32 }`
  - `VehicleHitDecalMsg { vehicle_id: u32, parent_bone: String, local_pos: [f32; 3], local_normal: [f32; 3], caliber_mm: f32, kind: ImpactKind, local_dir: [f32; 3], shell_style: u8 }`
  - `pub fn shell_decal_style(shell: &ShellDef) -> u8` and `pub fn external_detonation_tnt_kg(shell: &ShellDef, kind: ImpactKind, ricocheted: bool) -> f32` in `ballistics_plugin.rs`
- Produces (Java):
  - `ProjectileImpact(int projectileId, double[] pos, float[] normal, ImpactKind kind, Optional<Integer> hitVehicleId, float[] inDir, float caliberMm, float tntEqKg)` + 5-arg delegating constructor (`inDir = [0,-1,0], caliberMm = 0f, tntEqKg = 0f`)
  - `VehicleHitDecal(int vehicleId, String parentBone, float[] localPos, float[] localNormal, float caliberMm, ImpactKind kind, float[] localDir, int shellStyle)` + `SHELL_STYLE_KINETIC_AP..SHELL_STYLE_AUTOCANNON_BULLET` constants + 6-arg delegating constructor (`localDir = [0,0,-1], shellStyle = SHELL_STYLE_KINETIC_AP`)

- [ ] **Step 1: Write failing Rust protocol & detonation-yield tests**

In `crates/sector0_protocol/tests/wire_roundtrip.rs`, add roundtrip & validation tests:
- `projectile_impact_and_vehicle_hit_decal_v2_roundtrip_and_reject_invalid_fields`: encode/decode `ProjectileImpactMsg` with `in_dir = [0.0, -0.7, -0.714]`, `caliber_mm = 155.0`, `tnt_eq_kg = 11.3`, and `VehicleHitDecalMsg` with `local_dir = [0.2, -0.1, -0.97]`, `shell_style = 1`; assert negative `caliber_mm`, negative `tnt_eq_kg`, `NaN` in `in_dir`/`local_dir`, and `shell_style = 4` all return `Err(...)`.

In `crates/sector0_server/src/ballistics_plugin.rs` (`mod tests`), add:
- `external_detonation_tnt_and_shell_style_follow_spec_contract`: assert `external_detonation_tnt_kg` returns `0.0` for `m829a4` (`Apfsds`), `br412d_aphe` (`Aphe`), `dm105_155_smoke` (`SmokeShell`), and ricocheting `l15a2_155_he` (`ricocheted = true`); returns `11.3` for direct non-ricocheting `l15a2_155_he` (`Penetration`/`NonPenetration`/`TerrainBlast`); returns `>= 12.0` for `ImpactKind::TurretToss` even on kinetic `m829a4`; and `shell_decal_style` maps `m829a4`/`br412d_aphe -> 0`, `m830a1 -> 1`, `l15a2_155_he`/`m31_227_gmlrs -> 2`, `127x99_m33 -> 3`.

- [ ] **Step 2: Run Rust tests to verify they fail**

Run: `cargo test -p sector0_protocol --test wire_roundtrip` and `cargo test -p sector0_server external_detonation_tnt`
Expected: FAIL to compile due to missing fields / functions.

- [ ] **Step 3: Implement Rust ballistics, protocol, codec, and server emitters**

1. In `crates/sector0_ballistics/src/damage.rs`: add `pub hit_local_dir: [f32; 3]` to `BallisticHitOutcome`, populated via `bones.world_normal_to_bone_local(&bone, ray_dir.as_vec3()).unwrap_or([0.0, 0.0, -1.0])` on both external-module hit and armor-plate hit returns.
2. In `crates/sector0_protocol/src/{messages,codec}.rs`: add `SHELL_STYLE_*` constants and the new fields on `ProjectileImpactMsg` (`0x05`) and `VehicleHitDecalMsg` (`0x0F`); validate finite vectors, `caliber_mm >= 0.0`, `tnt_eq_kg >= 0.0`, and `shell_style <= 3` on both encode and decode.
3. In `crates/sector0_server/src/ballistics_plugin.rs`: implement `shell_decal_style` and `external_detonation_tnt_kg` (using `shell_explosion_params(shell).is_some()`), update all 7 `ProjectileImpactMsg` sites + `VehicleHitDecalMsg` site (fragments send `caliber_mm: 0.0, tnt_eq_kg: 0.0`; vehicle direct hits pass `ricocheted = outcome.ricochet_vel.is_some()`). Update `crates/sector0_server/src/vehicle_plugin.rs:6162` (`in_dir: [0.0, 1.0, 0.0], caliber_mm: 125.0, tnt_eq_kg: 12.0`).

- [ ] **Step 4: Run Rust tests to verify they pass**

Run: `cargo test -p sector0_protocol -p sector0_ballistics -p sector0_server`
Expected: PASS.

- [ ] **Step 5: Write failing Java protocol roundtrip test, implement Java lockstep codec, and verify**

1. In `client/src/test/java/com/sector0/client/protocol/Sector0CodecTest.java`, add `projectileImpactAndVehicleHitDecalExtendedFieldsRoundtripAndValidate` asserting big-endian roundtrip of `inDir`, `caliberMm`, `tntEqKg` (`0x05`) and `localDir`, `shellStyle` (`0x0F`) plus rejection of negative/NaN floats and `shellStyle = 4`. Also update existing `0x05`/`0x0F` byte-layout checks in `Sector0CodecTest.java` if any check fixed byte lengths.
2. Run: `cd client; .\gradlew.bat test --tests "*Sector0CodecTest*" --no-daemon` → Expected: FAIL.
3. Update `Sector0Messages.java` (`ProjectileImpact`, `VehicleHitDecal`, `SHELL_STYLE_*`, finite/non-negative/range guards + 5-arg/6-arg convenience constructors) and `Sector0Codec.java` (matching exact Rust big-endian wire order).
4. Run: `cd client; .\gradlew.bat test --tests "*Sector0CodecTest*" --no-daemon` → Expected: PASS.

- [ ] **Step 6: Commit**

```powershell
git add crates/sector0_ballistics/src/damage.rs crates/sector0_protocol/src/messages.rs crates/sector0_protocol/src/codec.rs crates/sector0_protocol/tests/wire_roundtrip.rs crates/sector0_server/src/ballistics_plugin.rs crates/sector0_server/src/vehicle_plugin.rs client/src/main/java/com/sector0/client/protocol/Sector0Messages.java client/src/main/java/com/sector0/client/protocol/Sector0Codec.java client/src/test/java/com/sector0/client/protocol/Sector0CodecTest.java
git commit -m "feat(protocol): carry impact direction, caliber, detonation yield, and armor decal style on sector0:v1"
```

---

### Task 2: Asymmetric Noisy Craters, Bedrock Cushion, Surface Block Conversion & Sparse Decals

**Files:**
- Modify: `crates/sector0_destruct/src/lib.rs:1-58`
- Modify: `crates/sector0_destruct/src/explosion.rs:1-301`
- Modify: `crates/sector0_server/src/destruct_plugin.rs:70-80,410-465`
- Modify: `crates/sector0_server/src/ballistics_plugin.rs:1036-1082,1850-2075`
- Test: `crates/sector0_destruct/tests/destruct_kernel.rs`, `crates/sector0_server/src/destruct_plugin.rs` (`#[cfg(test)] mod tests`)

**Interfaces:**
- Produces (`sector0_destruct`):
  - `ExplosionOptions { pub in_dir: [f32; 3], pub seed: u64 }` (`Default` sets `in_dir: [0.0, -1.0, 0.0], seed: 0`)
  - `CraterSurfaceMaterial { ScorchedCore, ChurnedSoil, ScorchedRim, CrackedMasonry }`
  - `BlockReplacement { pub pos: [i32; 3], pub material: CraterSurfaceMaterial }`
  - `DestructionResult { pub broken_blocks: Vec<[i32; 3]>, pub replaced_blocks: Vec<BlockReplacement>, pub decals: Vec<BlockDecal>, pub speed_loss_mps: f32 }`
  - `pub fn resolve_he_explosion_with_options(world: &impl DestructWorldQuery, journal: &mut SectorRestoreJournal, center: [f64; 3], blast_power: f32, max_crater_depth: i32, options: ExplosionOptions) -> DestructionResult`
  - `resolve_he_explosion(...)` delegates to `resolve_he_explosion_with_options(..., ExplosionOptions::default())`.
- Produces (`sector0_server`):
  - `ExplosionRequest` adds `pub in_dir: glam::Vec3, pub seed: u64`
  - `pub fn select_crater_replacement_block_name(orig_name: &str, material: CraterSurfaceMaterial, pos: [i32; 3], seed: u64) -> Option<&'static str>`

- [ ] **Step 1: Write failing tests in `crates/sector0_destruct/tests/destruct_kernel.rs` and `destruct_plugin.rs`**

Add tests in `destruct_kernel.rs`:
1. `grazing_he_crater_elongates_along_incoming_dir_and_has_non_identical_rim_with_seed`: grazing `in_dir = [0.0, -0.15, -0.988]` elongates broken span along `-Z` vs `X` (`span_z > span_x`) and shifts center forward (`avg_z < 0.0`); two distinct seeds produce different outer rim blocks while breaking the same inner core `[0, 64, 0]`.
2. `bedrock_cushion_preserves_scorched_floor_above_indestructible_and_still_breaks_1_block_floor`:
   - On 3-block dirt (`y = -61, -62, -63`) over `Indestructible` bedrock (`y = -64`) with `power = 10.4, max_crater_depth = 4`, `y = -61` and `-62` break, `-63` survives as `ScorchedCore` in `replaced_blocks`, and `-64` bedrock is untouched in both `broken_blocks` and `replaced_blocks`.
   - *(Review Focus #1)* On 1-block dirt (`y = -63`) directly over bedrock (`y = -64`), `-63` STILL breaks so craters never become zero-depth on thin floors, and `-64` bedrock stays untouched.
3. `crater_replacements_stay_tight_to_excavated_radius_and_overlapping_blasts_restore_originals`:
   - Verify `replaced_blocks` soil bands (`ScorchedCore`/`ChurnedSoil`/`ScorchedRim`) stay within `R_crater + 2.0` (never extending to `blast_power + 1.6`), while an intact masonry wall (`ReinforcedConcrete`/`BrickWall`) standing `4` blocks from a `power = 7.5` blast still gets `CrackedMasonry` via the `0.85 * radius` blast threshold.
   - *(Review Focus #2)* Fire a second blast overlapping the first after applying `replaced_blocks`; verify `journal.drain_restore_batch(usize::MAX)` restores the world to `original_snapshot` (every `grass_block` comes back as `grass_block`, not `coarse_dirt`).
4. `sparse_decal_policy_avoids_full_floor_polka_dot_tiling`:
   - Assert crater floor `BlastScorch` decal count is strictly `< 60%` of exposed floor blocks while still emitting both `BlastScorch` and `ShrapnelChips` decals on valid exposed faces.

Add unit test in `crates/sector0_server/src/destruct_plugin.rs`:
5. `crater_replacement_block_mapping_respects_material_and_keeps_rim_mostly_non_mud`: verify `grass_block + ScorchedCore` yields `mud`/`tuff`/`cobbled_deepslate`/`coarse_dirt`; `grass_block + ScorchedRim` yields `>= 75%` non-`MudCrater` blocks (`dirt`/`podzol`/`rooted_dirt`) across 64 positions; `bricks + CrackedMasonry` yields `cracked_stone_bricks`/`cobblestone`/`tuff`; `oak_planks`/`iron_block`/`bedrock` return `None`.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p sector0_destruct --test destruct_kernel`
Expected: FAIL to compile (`ExplosionOptions` / `replaced_blocks` undefined).

- [ ] **Step 3: Implement asymmetric noisy excavation, bedrock cushion, `R_crater` replacements, sparse decals, and server block mapping**

1. `crates/sector0_destruct/src/lib.rs`: export `ExplosionOptions`, `CraterSurfaceMaterial`, `BlockReplacement`, `resolve_he_explosion_with_options`, and add `pub replaced_blocks: Vec<BlockReplacement>` to `DestructionResult`.
2. `crates/sector0_destruct/src/explosion.rs`:
   - Compute `r_exc = ((power - 0.90) / 1.30).max(1.0)`, `grazing`, shifted anisotropic `eff_dist` (`shift = 0.28 * r_exc * grazing`, `scale_long = 1.0 + 0.24 * grazing`, `scale_lat = 1.0 - 0.14 * grazing`, `scale_y = 0.92`), and deterministic hash noise `±0.22 * power` applied to `remaining` when `eff_dist >= 0.55 * r_exc`.
   - Apply bedrock cushion: if `world.strength([x, y-1, z]) == Indestructible` AND (`broken_set.contains(&[x, y+1, z]) || world.strength([x, y+1, z]) == Air`), keep `pos` in `surviving_blocked` (unless it is the original surface block with no broken block above!).
   - Measure `r_crater` = max horizontal `eff_dist` across `broken_blocks`.
   - In the single post-excavation border/surface pass, classify `replaced_blocks` per Section 5.1 (`ScorchedCore`, `ChurnedSoil`, `ScorchedRim` relative to `r_crater`; `CrackedMasonry` on `BrickWall`/`ReinforcedConcrete` vertical/facing walls within `0.85 * radius` with clear ray), recording `journal.record_block(pos, world.raw_state_id(pos))` for every replaced block!
   - Emit sparse `BlockDecal` entries (`~35%` on soft crater floor/walls, `~65%` on masonry/hard walls, `~40%` `ShrapnelChips` on vertical/hard faces, skipping soft dirt/grass outer ground).
   - Update existing `destruct_kernel.rs` assertions that assumed zero `replaced_blocks` or unconditional floor `[0,61,0]` Up decal (verify floor still gets `ScorchedCore` replacement and sparse decals stay valid exposed faces).
3. `crates/sector0_server/src/destruct_plugin.rs` & `ballistics_plugin.rs`:
   - Pass `in_dir` and `seed` through `emit_shell_explosion` → `ExplosionRequest` → `resolve_he_explosion_with_options`.
   - Implement `select_crater_replacement_block_name(...)` + resolve via `blocks.0.default_state(name)` with safe fallback chain (`mud -> coarse_dirt -> dirt`, `tuff/cobbled_deepslate/cracked_stone_bricks -> cobblestone`), skipping `Indestructible` and `ShieldedVehicleFootprint`, emitting `BlockSetRequest`, and expanding `dirty_bounds` for `MapSurfaceAtlas::mark_dirty_rect`.

- [ ] **Step 4: Run Rust tests to verify they pass**

Run: `cargo test -p sector0_destruct -p sector0_server`
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add crates/sector0_destruct/src/lib.rs crates/sector0_destruct/src/explosion.rs crates/sector0_destruct/tests/destruct_kernel.rs crates/sector0_server/src/destruct_plugin.rs crates/sector0_server/src/ballistics_plugin.rs
git commit -m "feat(destruct): asymmetric noisy craters, bedrock cushion, soil conversion, and sparse decals"
```

---

### Task 3: Semi-Pixelated Procedural Atlases (`128×128`, `NEAREST`) & Rotated Seamless Block Decals

**Files:**
- Modify: `client/src/main/java/com/sector0/client/vfx/DecalTextureAtlas.java:20-405,547-784`
- Modify: `client/src/main/java/com/sector0/client/vfx/MuzzleBlastPool.java:36-41` (`SpriteKind` enum expansion)
- Modify: `client/src/main/java/com/sector0/client/vfx/Sector0VfxRenderer.java:1050-1061,1531-1595`
- Test: `client/src/test/java/com/sector0/client/vfx/VfxPoolsTest.java`

**Interfaces:**
- Produces (`DecalTextureAtlas`):
  - `TILE_PX = 32`, `ATLAS_PX = 128`, `ARMOR_TILE_PX = 32`, `ARMOR_ATLAS_PX = 128`, `VFX_TILE_PX = 32`, `VFX_ATLAS_PX = 128`
  - `public static int[] generateBlockDecalAtlasPixels()`
  - `public static float[] uvBounds(DecalKind kind, int variant)` (plus existing 1-arg `uvBounds(DecalKind)` delegating to `variant = 0`)
  - `public static float[] armorDecalUvBounds(int shellStyle, ImpactKind kind, int variant)` and `public static float[] armorHotRimUvBounds(int shellStyle, ImpactKind kind)` (plus existing 0-arg helpers delegating for compatibility)
  - `public static float[] vfxUvBounds(SpriteKind kind)` covering all 8 sprites: `SMOKE`, `EJECTA_CLUMP`, `FIRE`, `FLASH`, `SHOCKWAVE`, `SHOCK_DOME`, `EJECTA_PLUME`, `WISP`
- Produces (`Sector0VfxRenderer`):
  - `static int computeBlockDecalVariant(int bx, int by, int bz, int face)` (`0..3`), `static int computeBlockDecalRotSteps(int bx, int by, int bz, int face)` (`0..3`), `static boolean computeBlockDecalFlipU(int bx, int by, int bz, int face)`
  - `public static final double MAX_BLOCK_DECAL_RENDER_DIST_M = 120.0;`

- [ ] **Step 1: Write failing atlas & decal-rotation tests in `VfxPoolsTest.java`**

Add `semiPixelatedAtlasesHaveDistinctVariantsSeamlessScorchAndFullVfxCoverage`:
- Assert `generateBlockDecalAtlasPixels()` has length `128 * 128`; assert all 4 `BlastScorch` variants (`row 0, col 0..3`) differ pairwise (`Arrays.equals == false`) and do NOT form an identical centered solid disc (sample variance across border ring > 0); assert all 4 `ShrapnelChips` variants (`row 1, col 0..3`) differ pairwise.
- Assert `generateArmorDamageAtlasPixels()` has length `128 * 128`; assert 3 distinct variants each for `KineticAp` penetration, `Heat` penetration, `Ricochet` gouge (with asymmetric mass: `+U` exit burr wider/brighter than `-U` narrow entry), and `AutocannonBullet`; assert all tile corners are transparent (`alpha == 0`) and penetration cores stay deep black (`alpha == 255, R < 16`).
- Assert `generateVfxSpriteAtlasPixels()` has length `128 * 128`; assert all 8 `SpriteKind` tiles (`SMOKE`, `EJECTA_CLUMP`, `FIRE`, `FLASH`, `SHOCKWAVE`, `SHOCK_DOME`, `EJECTA_PLUME`, `WISP`) have transparent corners and `>= 40` visible pixels.
- Assert `computeBlockDecalVariant` / `computeBlockDecalRotSteps` across adjacent blocks `(0,-63,0)..(5,-63,5)` produce all 4 variants and multiple rotations.

- [ ] **Step 2: Run test to verify it fails**

Run: `cd client; .\gradlew.bat test --tests "*VfxPoolsTest*" --no-daemon`
Expected: FAIL to compile / size assertions fail.

- [ ] **Step 3: Implement `128×128` `NEAREST` atlases and rotated seamless block decals**

1. `MuzzleBlastPool.java`: expand `SpriteKind` to `{ SMOKE, EJECTA_CLUMP, FIRE, FLASH, SHOCKWAVE, SHOCK_DOME, EJECTA_PLUME, WISP }`.
2. `DecalTextureAtlas.java`:
   - Upgrade `ATLAS_PX`, `ARMOR_ATLAS_PX`, `VFX_ATLAS_PX` to `128` (`4×4` grid of `32×32` tiles, uploaded with `nearestClamp`).
   - Implement `generateBlockDecalAtlasPixels()` with 4 organic seamless semi-pixelated `BlastScorch` soot/char blotches (7-step alpha quantization, domain-warped fBM, irregular off-center distribution — NO centered circle!), 4 scattered `ShrapnelChips` clusters, `TrackRut`, and `BloodPool`.
   - Upgrade `generateArmorDamageAtlasPixels()` per Section 5.3 (Row 0: 3 kinetic AP petaled holes + narrow hot rim; Row 1: 2 HEAT radial-scorch pinholes + 1 HE hammered dent + wide hot rim; Row 2: 3 asymmetric tapered ricochet scrapes `-U → +U` + glowing hot-scrape mask; Row 3: 3 autocannon/bullet pocks).
   - Upgrade `generateVfxSpriteAtlasPixels()` with all 8 semi-pixelated `32×32` sprites (6–9 alpha bands, `NEAREST`).
3. `Sector0VfxRenderer.java`:
   - Update `uvForSpriteKind` to call `DecalTextureAtlas.vfxUvBounds(kind)`.
   - Update `emitDecalQuad` to cull beyond `MAX_BLOCK_DECAL_RENDER_DIST_M`, fetch `uvBounds(entry.kind(), variant)`, and apply deterministic 90° UV corner rotation + horizontal flip from `(b[0], b[1], b[2], face)`.
   - Update legacy tile-coord assertion in `VfxPoolsTest.java:850-938` to match the `128×128` layout.

- [ ] **Step 4: Run Java tests to verify they pass**

Run: `cd client; .\gradlew.bat test --tests "*VfxPoolsTest*" --no-daemon`
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add client/src/main/java/com/sector0/client/vfx/DecalTextureAtlas.java client/src/main/java/com/sector0/client/vfx/MuzzleBlastPool.java client/src/main/java/com/sector0/client/vfx/Sector0VfxRenderer.java client/src/test/java/com/sector0/client/vfx/VfxPoolsTest.java
git commit -m "feat(vfx): upgrade procedural decal, armor, and VFX atlases to 128x128 semi-pixelated NEAREST variants"
```

---

### Task 4: Trajectory-Aligned Multi-Variant Armor Decals (`VehicleHitDecal`)

**Files:**
- Modify: `client/src/main/java/com/sector0/client/render/Sector0WorldRenderer.java:2320-2610`
- Test: `client/src/test/java/com/sector0/client/render/RenderMathTest.java`

**Interfaces:**
- Consumes: `VehicleHitDecal.localDir()`, `VehicleHitDecal.shellStyle()`, `DecalTextureAtlas.armorDecalUvBounds(...)`, `DecalTextureAtlas.armorHotRimUvBounds(...)`
- Produces (`Sector0WorldRenderer`):
  - `public static float computeProjectedDecalAngleRad(Vector3f hullLocalDir, Vector3f faceU, Vector3f faceV, float fallbackAngleRad)`
  - `public static float[] clampRotatedDecalHalfExtents(float halfU, float halfV, float angleRad, float maxHalfU, float maxHalfV)` (returns `{clampedHalfU, clampedHalfV}` keeping rotated AABB strictly within `[-maxHalfU, maxHalfU] × [-maxHalfV, maxHalfV]`)
  - `public static int computeArmorDecalVariant(float[] localPos)` (`0..2`)

- [ ] **Step 1: Write failing tests in `RenderMathTest.java`**

Add `ricochetDecalProjectsAlongTrajectoryClampsWithinPlateAndHandlesDegenerateDir`:
- Project `dir = (0.707, 0.707, 0)` onto `faceU = (1,0,0), faceV = (0,1,0)` → angle ≈ `+PI/4` (`±1e-4`).
- Project `dir = (-1, 0, 0)` → angle ≈ `PI`.
- *(Review Focus #3)* Project `dir = (0, 0, 1)` (purely normal to face) or `dir = (0, 0, 0)` or `NaN` → returns finite `fallbackAngleRad`, never `NaN`.
- Call `clampRotatedDecalHalfExtents(0.60f, 0.24f, (float) (Math.PI / 4.0), 0.45f, 0.45f)` → verify `|cos|*hu + |sin|*hv <= 0.45f + 1e-4f` AND `|sin|*hu + |cos|*hv <= 0.45f + 1e-4f` AND aspect ratio `hu / hv` is preserved (`≈ 2.5`).
- Assert `computeArmorDecalVariant` across 20 positions yields all values `0, 1, 2`.

- [ ] **Step 2: Run test to verify it fails**

Run: `cd client; .\gradlew.bat test --tests "*RenderMathTest*" --no-daemon`
Expected: FAIL to compile.

- [ ] **Step 3: Implement trajectory-aligned armor decals & heavy-ricochet hot scrape in `Sector0WorldRenderer.java`**

1. Add `computeProjectedDecalAngleRad`, `clampRotatedDecalHalfExtents`, and `computeArmorDecalVariant`.
2. In `submitVehicleHitDecals`:
   - Transform `d.localDir()` via `bm.transformDirection(...)`, compute `rotAng = ricochet ? computeProjectedDecalAngleRad(hullDir, t1, t2, decalAngleRad(lp, true)) : decalAngleRad(lp, false)`.
   - Clamp rotated `(halfU, halfV)` via `clampRotatedDecalHalfExtents(...)` against `(proj.maxHalfU(), proj.maxHalfV())` and always rotate `(t1, t2)` by `rotAng` so angled ricochet gouges follow shell travel cleanly without ever overhanging plate edges.
   - Fetch UVs via `DecalTextureAtlas.armorDecalUvBounds(d.shellStyle(), d.kind(), computeArmorDecalVariant(lp))`.
   - In pass 3 (hot additive glow): allow heavy cannon ricochets (`ricochet && d.caliberMm() >= 40.0f && age < 3.0f`) to render the Row 2 glowing scrape strip with rapid `3.0 s` cooling (`heat = (1 - age/3.0)^2`), and use `armorHotRimUvBounds(d.shellStyle(), d.kind())` for non-ricochet hits.

- [ ] **Step 4: Run Java tests to verify they pass**

Run: `cd client; .\gradlew.bat test --tests "*RenderMathTest*" --tests "*VfxPoolsTest*" --no-daemon`
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add client/src/main/java/com/sector0/client/render/Sector0WorldRenderer.java client/src/test/java/com/sector0/client/render/RenderMathTest.java
git commit -m "feat(render): orient armor ricochet gouges along trajectory with multi-variant shell styles"
```

---

### Task 5: Multi-Phase Impact VFX, `BlastFlash`, `CraterSmolder`, Kinetic Geysers, Ricochet Spray & Salvo LOD

**Files:**
- Modify: `client/src/main/java/com/sector0/client/vfx/MuzzleBlastPool.java:23-60,604-615,871-1019,1328-1565`
- Modify: `client/src/main/java/com/sector0/client/vfx/Sector0ParticleEmitter.java:175-182,612-845`
- Modify: `client/src/main/java/com/sector0/client/vfx/Sector0VfxRenderer.java:226-260,395-430,958-1050,1343-1395`
- Modify: `client/src/main/java/com/sector0/client/audio/Sector0AudioEngine.java:862-884`
- Test: `client/src/test/java/com/sector0/client/vfx/VfxPoolsTest.java`

**Interfaces:**
- Consumes: `ProjectileImpact.{inDir(), caliberMm(), tntEqKg(), hitVehicleId(), kind()}`, `DecalTextureAtlas.vfxUvBounds(...)`
- Produces (`MuzzleBlastPool`):
  - Raised caps: `MAX_BILLBOARDS = 1800`, `MAX_DIRT_CLODS = 640`, `MAX_SPARKS = 800`, `MAX_BLAST_FLASHES = 32`, `MAX_CRATER_SMOLDERS = 16`
  - `public static final class BlastFlash` with `x(), y(), z(), rangeM(), currentIntensity(float partialTick), currentR(float partialTick), currentG(float partialTick), currentB(float partialTick), ageS(), lifetimeS()`
  - `public void spawnBlastFlash(double x, double y, double z, float rangeM, float peakIntensity, float lifetimeS)`
  - `public List<BlastFlash> blastFlashes()`
  - `public void spawnCraterSmolder(double x, double y, double z, float radiusM, float durationS)`
  - `public float computeAdaptiveBudgetScale(double distToCamM)`
  - `public void spawnDirectionalImpactSparks(double x, double y, double z, float nx, float ny, float nz, float inX, float inY, float inZ, ImpactKind kind, float scale, float budgetScale)`
- Produces (`Sector0ParticleEmitter`):
  - `public static float computeBlastVisualScale(float tntEqKg)` (`clamp(cbrt(tnt/2.5), 0.55, 2.45)`)
  - `void handleImpact(ClientLevel level, ProjectileImpact impact, LevelSolidBlockQuery solidQuery, double camX, double camY, double camZ)` (package-private testable entry or pure helper `spawnImpactVfx(...)` taking `MuzzleBlastPool`, `ProjectileImpact`, `TerrainProfile`, `double camDistM`, `SolidBlockQuery`)

- [ ] **Step 1: Write failing VFX scaling, archetype, ricochet, and salvo LOD tests in `VfxPoolsTest.java`**

Add tests:
1. `blastVisualScaleAndMultiPhaseArchetypesDifferByYieldAndTarget`:
   - Assert `computeBlastVisualScale(1.6f) < computeBlastVisualScale(11.3f) < computeBlastVisualScale(23.0f)` and bounds `[0.55, 2.45]`.
   - Terrain `155mm HE (11.3 kg)` impact spawns: `>= 1` `BlastFlash` (`range >= 70m`), `SHOCK_DOME` billboard, `EJECTA_PLUME` billboards, lingering `SMOKE` billboards with `lifetimeS >= 8.0f`, `DirtClod`s, and a `CraterSmolder` (which emits `WISP` billboards when stepped `1.0 s`).
   - Direct `155mm HE (11.3 kg)` hit on vehicle (`hitVehicleId = Optional.of(1), kind = PENETRATION, tntEqKg = 11.3f`) spawns `BlastFlash`, `SHOCK_DOME`, `FIRE`, and `SMOKE` (`lifetimeS >= 6.0f`), and **0** `EJECTA_PLUME` and **0** `CraterSmolder`.
   - Kinetic `120mm APFSDS (caliber=120, tnt=0)` hitting dirt (`hitVehicleId = empty, NON_PENETRATION`) spawns `EJECTA_PLUME` + `DirtClod`s and **0** `FIRE` billboards and **0** `BlastFlash`.
2. `ricochetSparksConcentrateAlongGrazingTangentAndSurviveDegenerateInDir`:
   - Grazing hit (`normal = [0,1,0], inDir = [0.966, -0.259, 0]`) spawns sparks whose average velocity dot `+X` tangent is `> 0.65` (directional spray, not symmetric cone) + brief `BlastFlash` (`range <= 18m`).
   - *(Review Focus #3)* Degenerate `inDir = [0, 0, 0]` produces all finite velocities and zero NaNs.
3. `blastFlashTwoStageDecayTransitionsFromWhitePeakToWarmOrangeTail`:
   - At `t = 0.02s` (`< 25%` life): `currentB > 0.55f` (white-gold peak); at `t = 0.16s` (`> 50%` life): `currentR > currentG > currentB` and `currentIntensity < peakIntensity * 0.4f`.
4. `grad40RocketSalvoRespectsAdaptiveLodAndPoolCaps`:
   - *(Review Focus #4)* Fire 40 consecutive `6.4 kg` `TERRAIN_BLAST` impacts at `40 m`: `computeAdaptiveBudgetScale` drops below `0.5f` once pool exceeds `50%`, `customBillboards().size() <= MAX_BILLBOARDS`, `blastFlashes().size() <= MAX_BLAST_FLASHES`, and later rockets still spawn a `BlastFlash` and `SMOKE` plume. At `220 m` distance, `computeAdaptiveBudgetScale(220.0) <= 0.36f` and spawns 0 `DirtClod`s.

- [ ] **Step 2: Run test to verify it fails**

Run: `cd client; .\gradlew.bat test --tests "*VfxPoolsTest*" --no-daemon`
Expected: FAIL to compile.

- [ ] **Step 3: Implement `MuzzleBlastPool`, `Sector0ParticleEmitter`, `Sector0VfxRenderer` distance culling, and `Sector0AudioEngine` fallback**

1. `MuzzleBlastPool.java`: implement `BlastFlash`, `CraterSmolder` (pruned when `world != null && !hasSolidSupportBelow` or expired), `computeAdaptiveBudgetScale(double distToCamM)`, `spawnDirectionalImpactSparks(...)`, raised caps (`1800 / 640 / 800 / 32 / 16`), and step/clear wiring.
2. `Sector0ParticleEmitter.java`: extract testable `emitImpactVfx(...)` implementing Section 5.4's exact routing (`TURRET_TOSS`, `BLOWOUT`, `tnt > 0 && terrain/infantry`, `tnt > 0 && vehicle`, kinetic terrain `>=40 / 20..39 / <20`, `RICOCHET`, armor `PENETRATION`/`NON_PENETRATION`) scaled by `computeBlastVisualScale(tnt)` and `budgetScale`. In `tick()`, resolve camera position once for `camDistM`.
3. `Sector0VfxRenderer.java`: add distance culling in `render` / `emitSmokeBillboards` / `emitAdditiveBillboards` (`DirtClod` & `SparkStreak` `> 96 m`, `CustomBillboard` `> 280 m`, or `> 480 m` when `ArtilleryStrategicCamera.shared().isActive()`).
4. `Sector0AudioEngine.java`: in `handleImpactSound`, when `meta == null` and `impact.caliberMm() > 0` or `impact.tntEqKg() > 0`, synthesize fallback `selectImpactSound(impact.kind(), impact.caliberMm(), false, impact.tntEqKg() >= 8.0f ? 10.0f : 4.0f)`.

- [ ] **Step 4: Run Java tests to verify they pass**

Run: `cd client; .\gradlew.bat test --tests "*VfxPoolsTest*" --tests "*Sector0AudioEngineTest*" --no-daemon`
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add client/src/main/java/com/sector0/client/vfx/MuzzleBlastPool.java client/src/main/java/com/sector0/client/vfx/Sector0ParticleEmitter.java client/src/main/java/com/sector0/client/vfx/Sector0VfxRenderer.java client/src/main/java/com/sector0/client/audio/Sector0AudioEngine.java client/src/test/java/com/sector0/client/vfx/VfxPoolsTest.java
git commit -m "feat(vfx): add warhead-scaled 4-phase impacts, lingering smoke, kinetic geysers, BlastFlash, and salvo LOD"
```

---

### Task 6: High-Priority `BlastFlash` Lighting & Localized Screen-Space Glare (`Params2.w`)

**Files:**
- Modify: `client/src/main/java/com/sector0/client/vfx/ConcussionController.java:14-264`
- Modify: `client/src/main/java/com/sector0/client/vfx/Sector0ParticleEmitter.java` (call `triggerVisualGlare` on `tnt_eq_kg >= 1.0` with LOS check)
- Modify: `client/src/main/java/com/sector0/client/render/Sector0ShaderBridge.java:76-140,235-266,318-390`
- Modify: `client/src/main/java/com/sector0/client/render/Sector0WorldRenderer.java:360-385,3795-3845`
- Modify: `client/src/main/resources/assets/sector0/shaders/post/s0_concussion.fsh:1-89`
- Test: `client/src/test/java/com/sector0/client/vfx/ConcussionAndBlastWaveTest.java`

**Interfaces:**
- Consumes: `MuzzleBlastPool.blastFlashes()`, `Sector0ShaderBridge.addPointLight(...)`, `Sector0ShaderBridge.UBO_VEC4_COUNT == 57`
- Produces (`ConcussionController`):
  - `public void triggerVisualGlare(double worldX, double worldY, double worldZ, float strength01, float durationS, boolean closeFullWash, boolean seatEnclosed, boolean firstPersonDayOptic)`
  - `public float visualGlare()`, `public boolean hasVisualGlare()`, `public boolean hasGlareWorldPos()`, `public double glareX()`, `public double glareY()`, `public double glareZ()`, `public boolean glareCloseWash()`, `public boolean hasAnyPostEffect()`
- Produces (`Sector0ShaderBridge`):
  - `public static float packScreenGlareUv(float u, float v)` (packs `u, v ∈ [-0.5, 1.5]` into `[0.01, 1000.99]`; returns `-1.0f` for invalid/full-screen)
  - `public static float[] unpackScreenGlareUv(float packed)` (mirror of GLSL formula for unit tests)
  - `public static float projectWorldToPackedGlareUv(Matrix4f viewProj, double relX, double relY, double relZ)` (returns `-1.0f` if `clip.w <= 1e-4` i.e. behind camera!)

- [ ] **Step 1: Write failing tests in `ConcussionAndBlastWaveTest.java`**

Add tests:
1. `localizedVisualGlareIsIndependentOfConcussionAndRespectsEnclosedArmorAndBehindCamera`:
   - Trigger `conc.triggerVisualGlare(10, 64, -20, 0.75f, 0.18f, false, false, false)` → assert `conc.visualGlare() > 0.7f`, `conc.hasAnyPostEffect() == true`, AND `conc.intensity() == 0.0f`, `conc.tinnitusGain() == 0.0f`, `conc.worldDuckGain() == 1.0f`, `conc.isActive() == false` (concussion state untouched!).
   - Enclosed 3P (`seatEnclosed = true, firstPersonDayOptic = false`) → `visualGlare() == 0.0f`.
   - Enclosed 1P day optic (`seatEnclosed = true, firstPersonDayOptic = true`) → `visualGlare()` strictly clamped `<= 0.22f` and `intensity() == 0.0f`.
   - Decay over `0.25 s` → `visualGlare() == 0.0f`, `hasAnyPostEffect() == false`.
   - *(Review Focus #4 & #5)* `packScreenGlareUv` + `unpackScreenGlareUv` roundtrip within `2e-3` across `(-0.4, 0.5)`, `(0.25, 0.75)`, `(1.3, 0.1)`. Using a perspective+lookAt `Matrix4f`, `projectWorldToPackedGlareUv` returns `>= 0.0f` for a point ahead-left (`glareU < 0.45`), and returns `-1.0f` (rejected!) for a point behind the camera (`clip.w <= 0`).
2. `shaderUboRemains57Vec4AndConcussionShaderHandlesLocalizedParams2W`:
   - Assert `Sector0ShaderBridge.UBO_VEC4_COUNT == 57` and `s0_concussion.fsh` reads `Params2.w` and computes aspect-corrected radial glare without breaking GLSL 330 syntax.

- [ ] **Step 2: Run test to verify it fails**

Run: `cd client; .\gradlew.bat test --tests "*ConcussionAndBlastWaveTest*" --no-daemon`
Expected: FAIL to compile.

- [ ] **Step 3: Implement `visualGlare`, `BlastFlash` priority lighting, `Params2.w` packing, and localized glare in `s0_concussion.fsh`**

1. `ConcussionController.java`: add `visualGlare` fields, `triggerVisualGlare(...)` (gating enclosed 3P to `0`, enclosed 1P day optic to `min(strength, 0.22f)`), decay inside `tick(dtS, seatEnclosed)` (clearing concussion on `seatEnclosed` while letting capped 1P optic glare decay cleanly), and `hasAnyPostEffect()`.
2. `Sector0ParticleEmitter.java`: on impacts with `tnt_eq_kg >= 1.0f`, compute camera eye/forward, check `dist < 55.0 * scale`, `dot(camFwd, toBlast) > -0.15`, unobstructed `level.clip(ClipContext.Block.VISUAL)`, and call `ConcussionController.shared().triggerVisualGlare(...)` (passing `seatEnclosed` and `firstPersonDayOptic = optics.firstPersonOptics() && !optics.isFlirActive() && !optics.isNvgActive()`).
3. `Sector0ShaderBridge.java`: add `beginFrame(..., double camX, double camY, double camZ)` overload (keeping existing signature delegating with `0,0,0`), store `frameCamX/Y/Z`, implement `packScreenGlareUv`, `unpackScreenGlareUv`, `projectWorldToPackedGlareUv`. In `uploadToBuffer`: if `glare > concFlash && !conc.glareCloseWash()`, compute `packed = projectWorldToPackedGlareUv(...)`; if `packed < 0.0f` (player turned away so blast is behind camera), suppress `glare` to `0.0f` and emit `Params2.w = -1.0f` (only `concFlash` renders); otherwise write `Params2.w = packed` and `ConcussionParams.y = Math.max(concFlash, glare)`. For `concFlash >= glare` or `glareCloseWash`, write `Params2.w = -1.0f`. Update `resolveConcussionFallbackPostEffect` to activate on `hasAnyPostEffect()` while still yielding to FLIR/NVG/Iris and blocking enclosed 3P.
4. `Sector0WorldRenderer.java`: pass `cam.x, cam.y, cam.z` at `:366` (`Sector0ShaderBridge.beginFrame(...)`), and in `submitDynamicVfxLights` submit `pool.blastFlashes()` FIRST via `Sector0ShaderBridge.addPointLight(...)` with `currentR/G/B` and `currentIntensity`.
5. `s0_concussion.fsh`: when `Params2.w >= 0.0`, decode `(glareU, glareV) ∈ [-0.5, 1.5]²`, compute `aspect = OutSize.x / max(OutSize.y, 1.0)`, `d = length((texCoord - vec2(glareU, glareV)) * vec2(aspect, 1.0))`, radial mask `mask = clamp(exp(-d * d * 5.0) + exp(-d * 2.2) * 0.42, 0.0, 1.0)`, and blend warm-white flash `vec3(1.0, 0.94, 0.80)` weighted by `flash * mask` (keeping full-screen wash when `Params2.w < 0.0`).

- [ ] **Step 4: Run Java tests to verify they pass**

Run: `cd client; .\gradlew.bat test --tests "*ConcussionAndBlastWaveTest*" --no-daemon`
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add client/src/main/java/com/sector0/client/vfx/ConcussionController.java client/src/main/java/com/sector0/client/vfx/Sector0ParticleEmitter.java client/src/main/java/com/sector0/client/render/Sector0ShaderBridge.java client/src/main/java/com/sector0/client/render/Sector0WorldRenderer.java client/src/main/resources/assets/sector0/shaders/post/s0_concussion.fsh client/src/test/java/com/sector0/client/vfx/ConcussionAndBlastWaveTest.java
git commit -m "feat(shaders,vfx): add BlastFlash dynamic lights and localized screen-space glare via Params2.w"
```

---

### Task 7: Two-Stage Snappy Camera Shake (Seismic + Damped Air Blast) & FOV Micro-Punch

**Files:**
- Modify: `client/src/main/java/com/sector0/client/vfx/BlastWaveScheduler.java:13-275`
- Modify: `client/src/main/java/com/sector0/client/input/CameraShakeController.java:11-407`
- Modify: `client/src/main/java/com/sector0/client/mixin/CameraMixin.java:472-493`
- Test: `client/src/test/java/com/sector0/client/vfx/ConcussionAndBlastWaveTest.java`, `client/src/test/java/com/sector0/client/input/VehicleCollisionAndShakeTest.java`

**Interfaces:**
- Produces (`BlastWaveScheduler`):
  - `public static final float SEISMIC_SPEED_MPS = 1600.0f; public static final float SEISMIC_MAX_RANGE_M = 75.0f; public static final float SEISMIC_MIN_TNT_KG = 1.5f;`
  - `public static float seismicArrivalDelaySeconds(double distM)`
  - `ScheduledWave` internally schedules seismic ground shock (`pendingCount()` and `tick()` return value remain strictly 1-per-event air-wave counts!).
- Produces (`CameraShakeController`):
  - `public void onSeismicGroundShock(float tntEqKg, float distM, boolean seatEnclosed)`
  - `public float sampleFovKickDeg(boolean firstPersonOptics)` (returns `[0, 3.5]` on foot / 3P, `[0, 1.2]` in 1P optics, decaying to `0` in `0.18 s`)

- [ ] **Step 1: Write failing two-stage camera shake & FOV tests in `ConcussionAndBlastWaveTest.java` and `VehicleCollisionAndShakeTest.java`**

Add tests:
1. `seismicShockArrivesBeforeAirBlastAtCloseRangeAndSkipsFarBlasts`:
   - `11.3 kg` explosion at `32 m`: seismic delay `~0.020 s`, air delay `~0.093 s`.
   - Step `dt = 0.03 s`: `pendingCount()` stays `1`, `arrived == 0`, `shake.sample(0.01f)` has non-zero crisp vertical/roll seismic jolt (`|pitchDeg| > 0.25f`), while `concussion.intensity() == 0.0f`.
   - Step another `0.08 s`: air wave arrives (`arrived == 1`), triggering directional snap + `sampleFovKickDeg(false) > 0.5f` and `sampleFovKickDeg(true) <= 1.2f`.
   - At `343 m` (`> 75 m`): seismic never fires (`trauma == 0` and `sample == ZERO` before `1.0 s`).
2. `blastKickHasCrispUnderdampedReboundAndEnclosedHullThumpPreservesQuarterTrauma`:
   - Verify blast kick exhibits sign-reversing damped rebound across `u ∈ [0.05, 0.75]` and clears to `ZERO` cleanly after decay.
   - Verify enclosed tank at `20 m` from `11.3 kg` blast keeps exact `enclosed.trauma() == exposed.trauma() * 0.25f` while producing a noticeable mechanical hull kick (`|roll| + |pitch| >= 0.45 deg`)!
   - Verify `sampleFovKickDeg` decays to `0.0f` after `0.25 s`.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd client; .\gradlew.bat test --tests "*ConcussionAndBlastWaveTest*" --tests "*VehicleCollisionAndShakeTest*" --no-daemon`
Expected: FAIL to compile.

- [ ] **Step 3: Implement seismic shock scheduling, underdamped spring blast kick, enclosed hull thump, and `CameraMixin` FOV kick**

1. `BlastWaveScheduler.java`: add `boolean seismicPending; float seismicDelayS;` to `ScheduledWave` (enabled when `sourceKind == SOURCE_EXPLOSION && tntEqKg >= 1.5f && distM <= 75.0`). In `tick`, decrement `seismicDelayS` and call `shakeController.onSeismicGroundShock(event.tntEqKg(), (float) distM, seatEnclosed)` once when `<= 1e-5f` without removing the wave or incrementing `arrived`.
2. `CameraShakeController.java`:
   - Implement `onSeismicGroundShock(...)` driving a dedicated short vertical/roll seismic impulse (`duration = 0.14 s`, does NOT modify `trauma`).
   - Update constants (`TRAUMA_DECAY_PER_S = 2.35f`, `MAX_PITCH_DEG = 3.2f`, `MAX_YAW_DEG = 1.9f`, `MAX_ROLL_DEG = 3.8f`, keep `ENCLOSED_BLAST_SCALE = 0.25f` for `trauma`, add `ENCLOSED_KICK_SCALE = 0.42f` for directional blast kick on `overpressure >= 4.0f`).
   - Replace `(1 - u)^2` blast kick envelope with crisp attack + damped spring rebound `attack * exp(-4.8 * u) * cos(u * 2.2 * PI) * (1 - u)` for blast-triggered kicks (keep smooth recoil kick for own cannon fire).
   - Add `fovKickDeg` / `fovKickAgeS` (`duration = 0.18 s`, peak `clamp(rawStrength * 3.5f, 0, 3.5f) * (seatEnclosed ? 0.35f : 1.0f)`) and `sampleFovKickDeg(boolean firstPersonOptics)`.
3. `CameraMixin.java` (`sector0$applyOpticsZoom` / `calculateFov`): apply `+fovKickDeg` on foot AND in vehicle (skipping when `ArtilleryStrategicCamera.shared().isActive()`, capping to `<= 1.2°` when `firstPersonOptics()`, clamping final FOV to `[1.0f, 170.0f]`).

- [ ] **Step 4: Run Java tests to verify they pass**

Run: `cd client; .\gradlew.bat test --tests "*ConcussionAndBlastWaveTest*" --tests "*VehicleCollisionAndShakeTest*" --no-daemon`
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add client/src/main/java/com/sector0/client/vfx/BlastWaveScheduler.java client/src/main/java/com/sector0/client/input/CameraShakeController.java client/src/main/java/com/sector0/client/mixin/CameraMixin.java client/src/test/java/com/sector0/client/vfx/ConcussionAndBlastWaveTest.java client/src/test/java/com/sector0/client/input/VehicleCollisionAndShakeTest.java
git commit -m "feat(camera): add two-stage seismic + damped spring blast shake and FOV micro-punch"
```

---

### Task 8: Full Build Verification & Live GPU QA (`sector0-qa` MCP)

**Files:**
- Verify only (plus any targeted visual-calibration tweaks discovered from live screenshots, committed cleanly).

- [ ] **Step 1: Run full Rust check & build suite**

Run:
```powershell
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --bin sector0_server
```
Expected: All commands exit 0 with zero warnings and zero test failures.

- [ ] **Step 2: Run full Java client test & jar suite**

Run:
```powershell
cd client; .\gradlew.bat test jar --rerun-tasks --no-daemon
```
Expected: `BUILD SUCCESSFUL`.

- [ ] **Step 3: Live GPU QA via `sector0-qa` MCP**

1. Start server (`qa_start_server`) and spawn client (`qa_spawn_client` + `qa_connect` as `Player375`, retry once on transient packet-125).
2. Capture & visually inspect screenshots via `read_file` for:
   - **155 mm / 120 mm HE terrain impact (day & night):** verify asymmetric noisy crater, churned `mud`/`coarse_dirt`/`gravel` floor & ragged rim (zero bedrock pool, zero polka-dot tiles), `BlastFlash` illumination + localized directional screen glare on the impact side, tall dark ejecta column, and lingering 10+ s battlefield smoke cloud.
   - **120 mm APFSDS terrain impact:** verify tall narrow dirt geyser with zero fireball.
   - **Angled armor ricochet & HEAT/APFSDS penetrations on target tank:** verify aligned elongated ricochet gouge, directional spark spray, distinct shell-style marks, zero plate overhang.
   - **BM-21 Grad multi-rocket salvo:** verify smooth visuals, adaptive LOD, zero floating debris/decals, and zero enclosed-tank concussion/3P glare.
   - **`/s0 restore` rollback:** verify replaced crater blocks restore cleanly to original flat grass.
3. Call `qa_stop_client` and `qa_stop_server`.
4. Commit any calibration fixes (if needed) after re-running Steps 1–2.
