# Artillery 3D Map, Track Physics, MLRS Visuals, Concussion & Russian UI Overhaul Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) to execute this plan in parallel conflict-free waves. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Deliver all 10 user-playtest fixes and upgrades — tilted 3D artillery map with MMB pan & 3D ballistic trajectory, fixed `V` LRF / `X` spotting / HIMARS map launch / HIMARS crane / MLRS physical rockets + timed replenishment + authentic backblast VFX, rock-solid tracked suspension & track splines on pits/steps, blast concussion + camera shake/sway, richer SPG/MLRS micro-details & textures, and full Russian UI localization — via a conflict-free 3-wave parallel subagent schedule.

**Architecture:** A tiny Wave 0 locks down shared protocol (`BlastWaveEventMsg 0x1B`, MLRS `rocket_tube_mask`), `SeatDef.is_enclosed`, and the 1-line HIMARS `reload_crane` parent fix. Wave 1 fans out 5 completely file-disjoint subagents across Rust physics, Rust server gameplay/ballistics, Java 3D artillery map, Java concussion/shake/shaders/audio, and the 4 SPG/MLRS asset packs. Wave 2 runs 2 file-disjoint Java polish agents (MLRS rockets/VFX/optics + full Russian HUD/i18n), followed by Wave 3 dual review, full Rust+Java test gates, live GPU QA, and PR merge.

**Tech Stack:** Rust (`sector0_protocol`, `sector0_data`, `sector0_ballistics`, `sector0_vehicle_physics`, `sector0_server`), Java 21 / Fabric MC 26.4-snapshot-7 (`client`), GLSL post-processing (`s0_concussion.fsh`), Blockbench `.geo.json`/`.png`.

**Specs:**
- `docs/superpowers/specs/2026-12-06-artillery-mlrs-and-ordnance-spec.md`
- `docs/superpowers/specs/2026-12-07-loitering-uav-blast-concussion-acoustics-spec.md` (§4–§5, §7.1; UAV-drone-only sections explicitly out of scope)

## Global Constraints

- **Ponytail rule:** Smallest complete solution; zero unrequested features or boilerplate; reuse existing wire formats (`MapTileChunk`, `TacticalMapSnapshot`, `IndirectSolution`) rather than inventing heavy new protocols.
- **Sector-0 invariants (`AGENTS.md`):** Zero `unwrap()`/`expect()`/`panic!()` outside `#[cfg(test)]`; finite-float guards; pure sim crates free of `bevy`/`tokio`/`mcrs`; strict Rust↔Java lockstep (`codec`, `tracks.rs ↔ TrackSplineSolver.java`, `geo.rs ↔ GeoModelLoader.java`).
- **Parallel-session isolation:** NEVER modify or stage parallel WIP files (`assets/uav/`, `assets/equipment/`, 7 parallel `assets/ordnance/*`, `sounds/uav/`, `sounds/crew/de/`, raw-EN `sounds/crew/usa/*`, or `docs/...uav...`). Note: `sounds.json` already contains `ballistics.supersonic_crack` — preserve existing entries cleanly.
- **Enclosed armor concussion immunity:** Crew inside `seat.is_enclosed == true` receive **0.0** visual/audio concussion from exterior blast waves (`0.25x` damped hull thump only); exposed seats (`bm21_grad` `gunner_override`, `is_enclosed: false`) and infantry on foot receive full blast concussion.
- **Pixel-art voxel aesthetic:** All 4 model/texture detail upgrades preserve existing bone names, pivots, and animated UV layouts, placing new micro-detail UVs in unused canvas space (70–92% free).

## Review Focus

1. **Slow reverse into 1–2 block pit (`chassis.rs`, `suspension.rs`, `vehicle_plugin.rs`):** Horizontal-only ramming must never zero `vel.y`, center fail-safe must never teleport `pos.y`, and unsupported pit wheels must never be yanked upward by span-clearance probes.
2. **HIMARS map firing at 100–1500 m (`ArtilleryMapScreen.java`, `indirect_fire.rs`):** Defaulting to `ARC_LOW` (never trapped in 2359 m `ARC_HIGH`), clear `AUTO-DEPLOY + FIRE` feedback, and explicit Russian block reasons (`Зона кабины`, `Слишком близко`, `Вне дальности`) with zero silent rejections.
3. **Artillery `V` LRF across C1/C2/C3 charges (`vehicle_plugin.rs`, `Sector0HudRenderer.java`):** Elevation lead solves the exact drag-aware 2D trajectory for the **active** propellant charge (not vacuum C3), landing on target at 300–1200 m instead of 65–266 m short.
4. **MLRS `X` spotting undeployed in 1P & 3P (`OpticsState.java`, `Sector0Keybinds.java`, `intel_plugin.rs`):** MLRS optics aim freely (not boresight-locked to `cab`/`launcher_turntable`), work without outriggers deployed, and misses do not consume the 5 s cooldown.
5. **X-Ray verdict decoupling under Russian localization (`XRayProjection.java`, `Sector0HudRenderer.java`):** Verdict coloring/banners branch on an enum/code, never on localized Russian strings, and all 4 Java test suites pass with updated assertions.

---

## Wave 0 — Shared Contract Foundation (Sequential Prerequisite, 1 Subagent)

### Task 0A: Protocol, `SeatDef.is_enclosed`, & HIMARS `reload_crane` Parent

**Files:**
- Modify: `crates/sector0_protocol/src/{messages.rs, codec.rs}` & `crates/sector0_protocol/tests/*`
- Modify: `client/src/main/java/com/sector0/client/protocol/{Sector0Messages.java, Sector0Codec.java}` & `client/src/test/java/com/sector0/client/protocol/Sector0CodecTest.java`
- Modify: `crates/sector0_data/src/vehicle.rs`, `client/src/main/java/com/sector0/client/model/{VehicleSpec.java, VehicleSpecLoader.java}`
- Modify: `assets/vehicles/bm21_grad/bm21_grad.sector0.json` (`gunner_override.is_enclosed: false`)
- Modify: `assets/vehicles/m142_himars/{m142_himars.geo.json, m142_himars.bbmodel}` (`reload_crane.parent = "launcher_boom"`)

**Interfaces:**
- Produces:
  - `ServerMessage::BlastWaveEvent(BlastWaveEventMsg)` (`id = 0x1B`): `{ origin: [f64; 3], tnt_eq_kg: f32, dir: [f32; 3], directivity: f32, source_kind: u8, max_radius_m: f32, emitted_tick: u32 }` (Rust + Java lockstep).
  - `VehicleStateMsg.rocket_tube_mask: u64` (bit `i = 1` means tube `i` in `rocket_pod_grid` is loaded; `0` for non-MLRS; synced in Rust + Java codec + golden vector).
  - `SeatDef.is_enclosed: bool` (serde default `true`; Java default `true`; `false` on `bm21_grad` exterior `gunner_override`).
  - `reload_crane` parented to `launcher_boom` in `m142_himars`.

- [ ] **Step 1:** Add Rust+Java round-trip and golden-vector codec tests for `BlastWaveEventMsg (0x1B)` and `VehicleStateMsg.rocket_tube_mask`, plus `GeoAndTrackSolverTest` check that `m142_himars` `reload_crane` elevates with `launcher_boom`.
- [ ] **Step 2:** Implement Rust & Java protocol fields, `SeatDef.is_enclosed`, and reparent `reload_crane` to `launcher_boom` in `m142_himars.geo.json` and `m142_himars.bbmodel`.
- [ ] **Step 3:** Run `cargo test -p sector0_protocol -p sector0_data` and `.\gradlew.bat test --tests "*Sector0CodecTest*"`.

---

## Wave 1 — 5 Parallel File-Disjoint Subagents

### Task 1A: Track & Suspension Physics + Conforming Track Spline Stabilizer

**Files:**
- Modify: `crates/sector0_vehicle_physics/src/{chassis.rs, suspension.rs, tracks.rs}`
- Modify: `crates/sector0_vehicle_physics/tests/abrams_physics.rs`
- Modify: `client/src/main/java/com/sector0/client/model/TrackSplineSolver.java`
- Modify: `client/src/test/java/com/sector0/client/model/GeoAndTrackSolverTest.java`

**Interfaces:**
- Consumes: unchanged `VehicleChassisState`, `TrackSideDef`, `TrackSplineSolver.solve(...)` signatures.
- Produces: jerk-free slow pit reverse, symmetric straight-on step climbing, front-sprocket end-chord parity (`pzh_2000`), stable deployed roll damping (`<= 0.45`), and constant-count revolution-independent track splines in both Rust & Java.

- [ ] **Step 1:** Write failing regression tests in `abrams_physics.rs` (slow reverse into 2-block pit: bounded `|Δpos.y| <= 0.06 m/tick`, `|Δroll| <= 2°/tick`, zero upward pit-wheel snap; straight-on 1-block step: `|roll| < 0.5°`; deployed Msta-S roll damping stability; PzH 2000 end-chord Z ordering) and `GeoAndTrackSolverTest.java` (1000 m travel + wheel compression causes zero link-count pop or multi-link phase jump; smooth link pitch across wheel rims).
- [ ] **Step 2:** Fix `chassis.rs`: penetration-weighted underside support (eliminating `-outer_x` roll ping-pong), rate-limited underside & center fail-safe (`<= 0.035 m/substep`, removing raw `state.pos.y = min_y`), smooth roof-cutoff taper over `0.25 m`, capped perimeter push (`0.12 m`), capped lateral roll-transfer torque, symmetric forward/reverse `traction_fwd` smoothstep, smooth low-speed hold ramp & wider reverse governor band (`max(0.22*v, 0.6)`), and bounded per-substep pitch/roll `Δangular_vel`.
- [ ] **Step 3:** Fix `suspension.rs`: smooth bottom-engagement ramp over `0.06 m` at `-travel_down_m` (eliminating spring/damper `0 -> 98 kN` cliff), smooth ceiling taper, chamfered lateral probes, gentler `MAX_COMPRESS_RATE_U_PER_S`, front/rear drum Z-sorting for `pzh_2000` end-chords, prevent `eval_track_span_clearance` from lifting ungrounded pit wheels, cap roll damping so `(c_roll/I_zz)*dt_sub <= 0.45`, and remove `grounded_count` increment from end-roller probes.
- [ ] **Step 4:** Fix `tracks.rs` & `TrackSplineSolver.java` in strict lockstep: fixed `restTotalLen` & constant link count (`uPhase = remEuclid(travelDistance, restTotalLen) / restTotalLen`), exact threshold-free circle-to-circle external tangent rim wrap, smoothstepped catenary sag taper (`smoothstep(3.0, 0.5, absDy)`), and chord-based link pitch `sampleLoop(s ± 0.5*linkLen)`.
- [ ] **Step 5:** Run `cargo test -p sector0_vehicle_physics` and `.\gradlew.bat test --tests "*GeoAndTrackSolverTest*"`.

---

### Task 1B: Server Artillery LRF (`V`), Spotting (`X`), MLRS Ammo/Replenish, Ramming Fix, `BlastWaveEvent`, & Russian `/s0`

**Files:**
- Create: `crates/sector0_ballistics/src/blast_physics.rs`
- Modify: `crates/sector0_ballistics/src/lib.rs`
- Modify: `crates/sector0_server/src/{vehicle_plugin.rs, intel_plugin.rs, indirect_fire.rs, commands.rs}`
- Modify: `crates/sector0_server/tests/{artillery_mlrs_e2e.rs, war_thunder_e2e.rs}`

**Interfaces:**
- Consumes: Task 0A `BlastWaveEventMsg (0x1B)`, `VehicleStateMsg.rocket_tube_mask`, `SeatDef.is_enclosed`.
- Produces:
  - `sector0_ballistics::blast_physics::{compute_overpressure_kpa, muzzle_blast_tnt_eq_kg, shockwave_arrival_time_s, concussion_intensity_01}`.
  - Accurate drag-and-charge-aware `V` LRF elevation lead (solving active charge or auto-selecting direct charge on SPGs).
  - Deploy-independent `X` spotting (`3.0°` half-cone, miss does NOT trigger 5 s cooldown, range `900 m`).
  - MLRS finite `rocket_tube_mask: u64` occupancy tracking, per-tube rear backblast origin, and automatic timed replenishment (fast near supply pad: Grad `1.2 s`/rocket, HIMARS `4 s`/rocket or `25 s` full pod; slower field self-replenish after `5 s` idle & stationary: Grad `6 s`/rocket, HIMARS `12 s`/rocket).
  - Horizontal-only leading-edge ramming (never zeroes falling `vel.y`).
  - `BlastWaveEventMsg (0x1B)` broadcast on HE/rocket explosions, cannon muzzles `>= 100 mm`, and MLRS backblasts.
  - Russian `/s0` chat responses in `commands.rs`.

- [ ] **Step 1:** Write failing unit/E2E tests: `pzh_2000` & `msta_s_2s19m2` `V` LRF at 600 m and 1000 m lands within 15 m of target on C2/C3; `X` spotting succeeds from undeployed `bm21_grad`/`m142_himars` and misses keep cooldown 0; MLRS empties `rocket_tube_mask` to `0`, blocks firing at `0`, and replenishes tubes over time; pit fall never zeroes `vel.y` via ramming; `blast_physics` Hopkinson–Cranz/Sadovsky/Gurney–Bowen accuracy.
- [ ] **Step 2:** Implement `blast_physics.rs` and wire `BlastWaveEventMsg` emission in `vehicle_plugin.rs` / `ballistics_plugin.rs` (wait: if `ballistics_plugin.rs` is needed, Task 1B owns `ballistics_plugin.rs` exclusively — zero overlap with other agents!).
- [ ] **Step 3:** Fix `V` LRF elevation solver in `vehicle_plugin.rs` using `simulate_ballistic_2d` with `v.active_charge_index` and exact pitch rotation (no 14.3° vacuum cap); fix `X` spotting cone & miss-cooldown in `intel_plugin.rs`; implement `rocket_tube_mask`, per-tube rear backblast origin, and timed replenishment in `vehicle_plugin.rs`; fix horizontal leading-edge ramming in `vehicle_plugin.rs`; translate the 15 `/s0` chat strings in `commands.rs`.
- [ ] **Step 4:** Run `cargo test -p sector0_ballistics -p sector0_server`.

---

### Task 1C: Tilted 3D Artillery Map, MMB Pan, 3D Trajectory Arc, HIMARS Launch Fix & Compact Russian Map UI

**Files:**
- Modify: `client/src/main/java/com/sector0/client/map/{ArtilleryMapScreen.java, SatelliteTileCache.java}`
- Modify: `client/src/test/java/com/sector0/client/map/ArtilleryMapTest.java`

**Interfaces:**
- Consumes: existing `MapTileChunk` (`top_y`, `top_rgb`, `side_rgb`, `surface_flags`), `TacticalMapSnapshot`, `IndirectSolution`, `ShellDef`.
- Produces:
  - Tilted 3D/2.5D projection (`pitchDeg ~ 38°`, yaw-rotatable or N-up with subtle tilt) extruding 3D terrain/building/foliage columns from cached `MapTileChunk` cells + 3D unit/target markers standing on `top_y`.
  - **MMB drag** panning (`button == 2`) + scroll zoom around ground hit point + LMB target/line placement + RMB pin remove (and fallback RMB drag if desired, keeping MMB primary as requested).
  - Live **3D ballistic trajectory arc** (replayed from `origin`, `target_yaw_rad`, `target_pitch_rad`, `resolved_charge`, `ShellDef` drag/rocket motor) curving through 3D space over the 3D terrain with ground shadow line, 3D impact dispersion ellipse, and red obstacle-collision marker.
  - **HIMARS launch fix:** default `arc = ARC_LOW` (26–2574 m), expose compact `НИЗК` / `ВЫС` arc toggle where `allow_high_angle` is true, clear 1-click `[РАЗВЕРНУТЬ И ОГОНЬ]` / `[ОГОНЬ]`, and explicit Russian rejection badge (`Слишком близко`, `Зона кабины`, `Нужны опоры`, `Вне дальности`, `Нет ракет`) — zero silent clicks.
  - **Compact Russian map panel:** strip verbose prose; hide MRSI / "3 выстрела" completely whenever `mrsiMaxRounds < 2` (and hide multi-salvo buttons whenever `salvoPresets.size() <= 1`); keep only concise Russian icons/labels (`ОГОНЬ`, `СТОП`, `ОПОРЫ`, `СБРОС`, `ЗАЛП`, `ЗАРЯД`, `ДУГА`).

- [ ] **Step 1:** Write/update unit tests in `ArtilleryMapTest.java` covering tilted `worldToScreen3D`/`screenToWorld3D` round-trip, MMB pan delta, 3D ballistic arc sampling (apex & obstacle clip), HIMARS defaulting to `ARC_LOW` and accepting targets at 400 m, and single-shot SPG hiding MRSI/multi-salvo buttons.
- [ ] **Step 2:** Expose raw per-cell height/color/flag accessors on `SatelliteTileCache` and implement the tilted 3D voxel/column terrain + 3D object + 3D ballistic arc renderer in `ArtilleryMapScreen.java` (drawing back-to-front painter's order in clipped map viewport for rock-solid 60 FPS).
- [ ] **Step 3:** Wire MMB panning, fix HIMARS `ARC_LOW` default + explicit rejection feedback, and redesign the right-side panel into a compact Russian control layout hiding unsupported MRSI/salvo buttons.
- [ ] **Step 4:** Run `.\gradlew.bat test --tests "*ArtilleryMapTest*"`.

---

### Task 1D: Concussion, Delayed Blast Shake, Nearby-Gunfire Sway & Wave Acoustics

**Files:**
- Create: `client/src/main/java/com/sector0/client/vfx/{ConcussionController.java, BlastWaveScheduler.java, SupersonicCrackSolver.java}`
- Create: `client/src/main/java/com/sector0/client/audio/ConcussionAudioMixer.java`
- Create: `client/src/main/resources/assets/sector0/shaders/post/s0_concussion.fsh`
- Create: `client/src/main/resources/assets/sector0/post_effect/concussion.json`
- Modify: `client/src/main/resources/assets/sector0/post_effect/{cinema_low.json, cinema_medium.json, cinema_high.json}`
- Modify: `client/src/main/java/com/sector0/client/vfx/CameraShakeController.java`
- Modify: `client/src/main/java/com/sector0/client/mixin/{CameraMixin.java, GameRendererMixin.java}`
- Modify: `client/src/main/java/com/sector0/client/render/Sector0ShaderBridge.java` (`UBO_VEC4_COUNT: 56 -> 57`)
- Modify: `client/src/main/java/com/sector0/client/audio/Sector0AudioEngine.java`
- Test: Create `client/src/test/java/com/sector0/client/vfx/ConcussionAndBlastWaveTest.java`

**Interfaces:**
- Consumes: Task 0A `BlastWaveEventMsg (0x1B)` & `SeatDef.is_enclosed`; existing `MedicalStateMsg.aim_sway_mult`; existing `sounds.json` entries (`abrams.concussion_ring`, `ballistics.supersonic_crack`).
- Produces:
  - `BlastWaveScheduler.enqueue(BlastWaveEventMsg)` + `tick(dtS, listenerPos, seatEnclosed)` driving speed-of-sound delayed `CameraShakeController.onBlastWaveArrival(...)` and `ConcussionController.applyBlast(...)`.
  - `CameraShakeController.sample(dtS)` + subtle low-frequency concussion/nearby-gunfire/medical camera sway applied in `CameraMixin` **both on-foot AND seated** (never returning early when `seat == null`!).
  - Strict `100%` concussion immunity when `seat.isEnclosed() == true` (`0.25x` damped hull shake only).
  - `s0_concussion.fsh` (UV heat/shock distortion, subtle RGB diplopia, peripheral radial blur, flash/vignette) active in both `cinema_*.json` AND standalone `post_effect/concussion.json` when `ShaderTier.OFF`.
  - `ConcussionAudioMixer` (smooth tinnitus loop + world gain ducking `3–15 s`) and `SupersonicCrackSolver` (nearby passing `>= 40mm` shells trigger crack audio + micro-flinch `trauma += 0.08`).

- [ ] **Step 1:** Write unit tests in `ConcussionAndBlastWaveTest.java`: arrival delay (`dist / 343 m/s`), enclosed armor returns `concussion == 0` with `0.25x` shake, exposed seat/on-foot triggers proportional concussion (`3–15 s`), nearby gunfire (`15–80 m`) triggers subtle camera sway/tremor on-foot, `aim_sway_mult > 1` modulates sway, and `UBO_VEC4_COUNT == 57` packs finite values.
- [ ] **Step 2:** Implement `ConcussionController`, `BlastWaveScheduler`, `SupersonicCrackSolver`, and `ConcussionAudioMixer`; extend `CameraShakeController` with `onBlastWaveArrival` and low-frequency gunfire/concussion/medical sway; update `CameraMixin` so on-foot camera applies shake + sway too.
- [ ] **Step 3:** Add `s0_concussion.fsh`, `post_effect/concussion.json`, patch `cinema_{low,medium,high}.json`, expand `Sector0ShaderBridge` UBO to 57 `vec4`, and wire `GameRendererMixin` + `Sector0AudioEngine` (routing `BlastWaveEventMsg` in `ClientWorldState` / `Sector0ClientMod` — note: coordinate 1 hook line in `Sector0ClientMod.java` during Wave 2A or expose static handler called by `Sector0ClientMod`).
- [ ] **Step 4:** Run `.\gradlew.bat test --tests "*ConcussionAndBlastWaveTest*"`.

---

### Task 1E: SPG & MLRS Micro-Detail Geometry & Richer Pixel-Art Texture Shading

**Files:**
- Modify: `assets/vehicles/pzh_2000/{pzh_2000.geo.json, pzh_2000.bbmodel, pzh_2000.png}`
- Modify: `assets/vehicles/msta_s_2s19m2/{msta_s_2s19m2.geo.json, msta_s_2s19m2.bbmodel, msta_s_2s19m2.png}`
- Modify: `assets/vehicles/bm21_grad/{bm21_grad.geo.json, bm21_grad.bbmodel, bm21_grad.png}`
- Modify: `assets/vehicles/m142_himars/{m142_himars.geo.json, m142_himars.bbmodel, m142_himars.png}` (preserving Task 0A's `reload_crane.parent = "launcher_boom"`!)

**Interfaces:**
- Consumes: existing bone names, pivots, and animated UV layouts (do NOT move any existing UV rects or track/wheel/door/steering_wheel pivots!).
- Produces:
  - Crisp pixel-art surface detailing directly on existing UV faces (panel seams, bolt rows, bevel highlights, dark engine/HVAC louvres, exhaust soot, lower-hull mud/dust gradients, tactical/warning stencils) lifting sharp-edge density dramatically across all 4 vehicles (especially `m142_himars` CARC tan!).
  - Targeted low-poly micro-detail cubes added inside existing static sub-bones (mapped into unused 70–92% canvas space): PzH 2000 hedgehog roof armor tiles, stowage rails, hatches & tow cables; Msta-S turret ZIP boxes, roof vents, unditching log & conveyor ribs; Grad tube clamping bands, elevation handwheel, cab steps, wipers & fuel straps; HIMARS cab boarding ladder, grab handles, wipers, tow shackles, crane pulleys & heat shield.

- [ ] **Step 1:** Paint crisp panel seams, rivets, dark louvres, weathering gradients, exhaust soot, and shade variation onto all 4 `.png` textures (keeping cutout cab glass alpha=0 centers untouched!).
- [ ] **Step 2:** Add targeted micro-detail cubes into existing parent bones in `.geo.json` and `.bbmodel` with UVs placed in unused canvas margins (preserving all pivots, `reload_crane -> launcher_boom`, and `deco_bones` compatibility).
- [ ] **Step 3:** Verify `cargo test -p sector0_data` and `.\gradlew.bat test --tests "*GeoAndTrackSolverTest*"` pass with zero UV out-of-bounds or broken cubes.

---

## Wave 2 — 2 Parallel Client Integration & Localization Subagents (Zero File Overlap)

### Task 2A: Physical MLRS Rockets in Tubes, Authentic Rocket Exhaust/Backblast VFX, MLRS Free-Aim Optics & Blast Wiring

**Files:**
- Modify: `client/src/main/java/com/sector0/client/render/Sector0WorldRenderer.java`
- Modify: `client/src/main/java/com/sector0/client/vfx/{MuzzleBlastPool.java, Sector0VfxRenderer.java, Sector0ParticleEmitter.java}`
- Modify: `client/src/main/java/com/sector0/client/input/{OpticsState.java, VehicleInputController.java, Sector0Keybinds.java}`
- Modify: `client/src/main/java/com/sector0/client/Sector0ClientMod.java`
- Modify: `client/src/main/java/com/sector0/client/state/VehicleClientEntity.java`

**Interfaces:**
- Consumes: Task 0A `rocket_tube_mask` + `BlastWaveEventMsg`; Task 1D `BlastWaveScheduler` + `ConcussionController` + `SupersonicCrackSolver`.
- Produces:
  - Physical loaded rockets rendered inside `bm21_grad` (`rocket_pack_40`, 4×10 grid) and `m142_himars` (`rocket_pod_6`, 2×3 grid) driven live by `rocket_tube_mask` (firing visibly empties tubes; timed replenishment visibly refills them!).
  - Dedicated `spawnRocketBackblast(...)` VFX: narrow directional rear flame+smoke cone originating from the **exact fired tube rear** — zero tank sideways muzzle-brake petals, zero giant 12 m shockwave ring, zero front tank-cannon blast on MLRS, and smooth tube-exit plume ramp on in-flight rockets.
  - Free-aim MLRS 1P optics (`mlrs_panoramic_sight` / `himars_fire_control` behave as free-aiming sight instead of boresight-locked `cab`/`launcher_turntable`) so `X` spotting works effortlessly in 1P and 3P without outriggers.
  - Wired `BlastWaveEventMsg` dispatch in `Sector0ClientMod` (including on-foot listener pos!) + Russian boarding/door/seat prompts in `VehicleInputController.java` + `JITTER_BUFFER_NS = 85_000_000L`.

- [ ] **Step 1:** Wire `BlastWaveEventMsg` + on-foot `localPos` in `Sector0ClientMod.java`; update `OpticsState` so MLRS optics allow free look/spotting; translate `VehicleInputController` prompts to Russian (`[F] Открыть дверь`, `[ПКМ] Сесть (Водитель) | [F] Закрыть`, `[E] Сесть в ...`).
- [ ] **Step 2:** Render physical rockets per occupied bit in `rocket_tube_mask` for `bm21_grad` (40 tubes) and `m142_himars` (6 tubes) inside `Sector0WorldRenderer.java`, and smoothly ramp `emitRocketPlume` length over the first `0.12 s` after launch so the tail flame never clips back through the pod.
- [ ] **Step 3:** Replace tank-cannon `MuzzleFlash`/sideways petals/giant ring on MLRS in `MuzzleBlastPool.java`, `Sector0VfxRenderer.java`, and `Sector0ParticleEmitter.java` with a clean directional rear tube backblast flame + smoke cone and subtle front ignition puff.
- [ ] **Step 4:** Run `.\gradlew.bat test --tests "*VehicleInputAndOpticsTest*"`.

---

### Task 2B: Full Russian UI Localization (HUD, X-Ray, Shaders, Keybinds & Tests)

**Files:**
- Create: `client/src/main/resources/assets/sector0/lang/{ru_ru.json, en_us.json}`
- Modify: `client/src/main/java/com/sector0/client/hud/{Sector0HudRenderer.java, XRayProjection.java, Sector0ShadersScreen.java}`
- Modify: `client/src/main/java/com/sector0/client/render/Sector0ShaderConfig.java`
- Modify: `client/src/main/java/com/sector0/client/mixin/VideoSettingsScreenMixin.java`
- Modify: `client/src/main/java/com/sector0/client/vfx/OpticPostEffectController.java`
- Modify: `client/src/test/java/com/sector0/client/hud/{VehicleHologramAndHudTest.java, XRayProjectionTest.java}`
- Modify: `client/src/test/java/com/sector0/client/input/VehicleInputAndOpticsTest.java`

**Interfaces:**
- Consumes: Task 1B active-charge LRF / timed reload telemetry; Task 2A Russian prompt strings.
- Produces: Complete, concise Russian localization across every HUD element (compass `С/СВ/В/ЮВ/Ю/ЮЗ/З/СЗ`, optics, telemetry, ammo chips, quadrant bar with active-charge LRF tick & rocket replenish timer, spotting `[X] ЦЕЛЬ ОТМЕЧЕНА` / `[X] НЕТ ЦЕЛИ`, medical bar, X-Ray modules & verdicts decoupled via enum, shaders menu, and all 24 keybind names in `ru_ru.json`/`en_us.json`).

- [ ] **Step 1:** Decouple `Sector0HudRenderer.java:2012-2013, 2571-2573` from English verdict strings by exposing a verdict enum/flag on `XRayProjection`, and fix HUD LRF tick (`Sector0HudRenderer.java:957`) to use active propellant charge velocity + hide misleading `SALVO x1` chip on HIMARS.
- [ ] **Step 2:** Translate all UI labels across `Sector0HudRenderer.java`, `XRayProjection.java`, `Sector0ShadersScreen.java`, `Sector0ShaderConfig.java`, `VideoSettingsScreenMixin.java`, `OpticPostEffectController.java`, and add `lang/ru_ru.json` + `lang/en_us.json` for all 24 `key.sector0.*` keybinds.
- [ ] **Step 3:** Update test assertions in `VehicleHologramAndHudTest.java`, `XRayProjectionTest.java`, and `VehicleInputAndOpticsTest.java` and run `.\gradlew.bat test jar --rerun-tasks --no-daemon`.

---

## Wave 3 — Dual Review, Full Verification, Live GPU QA & PR Merge

- [ ] **Step 1 (Parallel Dual Code Review):**
  - Reviewer A (`research`): Rust physics (`chassis.rs`, `suspension.rs`, `tracks.rs`), `blast_physics.rs`, `vehicle_plugin.rs`, `intel_plugin.rs`, `commands.rs`, protocol lockstep.
  - Reviewer B (`research`): Java 3D map, concussion/shaders/audio, MLRS physical rockets & backblast VFX, Russian UI & X-Ray verdict decoupling, 4 updated models/textures.
- [ ] **Step 2 (Fix any review findings + Full Build/Test Gate):**
  - Rust: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo build --bin sector0_server`.
  - Java: `cd client; .\gradlew.bat test jar --rerun-tasks --no-daemon`.
- [ ] **Step 3 (Live GPU QA via `sector0-qa` MCP — 1 `self` subagent):**
  - Inspect screenshots of: (a) tilted 3D artillery map with 3D buildings, MMB pan, 3D trajectory arc, compact Russian UI, Msta-S hiding MRSI, and HIMARS successfully firing from map; (b) `bm21_grad` & `m142_himars` physical rockets depleting & replenishing, `reload_crane` elevating with HIMARS pod, authentic rear rocket backblast; (c) all 4 upgraded detailed SPG/MLRS models; (d) slow reverse into pit & 1-block step with smooth tracks/roadwheels; (e) `V` LRF hit on distant target, `X` spotting undeployed from MLRS, and blast concussion + gunfire camera sway on-foot vs enclosed tank.
- [ ] **Step 4 (Clean PR & Server Restart):**
  - Stage ONLY task files (excluding all parallel UAV/audio WIP), commit, push, open & merge PR into `main`, and restart `target\debug\sector0_server.exe` on `localhost:25565`.
